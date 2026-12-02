use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use super::manifest::{self, Entry, Inventory};
use super::{DirectoryId, OutputError, win};

type Check<'a> = &'a dyn Fn() -> Result<(), OutputError>;

fn split(path: &str) -> (&str, &OsStr) {
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    (parent, OsStr::new(name))
}

fn manifest_bytes(root: &File, check: Check<'_>) -> Result<(File, Vec<u8>), OutputError> {
    let mut file = win::read_file(root, OsStr::new(manifest::NAME))?;
    let len = win::file_size(&file)?;
    if len > manifest::BUDGET {
        return Err(OutputError::InvalidPackage);
    }
    let mut raw = Vec::new();
    let mut chunk = [0u8; 65536];
    let mut remaining = len;
    while remaining != 0 {
        check()?;
        let count = remaining.min(chunk.len() as u64) as usize;
        file.read_exact(&mut chunk[..count])?;
        raw.extend_from_slice(&chunk[..count]);
        remaining -= count as u64;
    }
    Ok((file, raw))
}

fn payload<'a>(root: &'a File, dirs: &'a BTreeMap<&str, File>, parent: &str) -> &'a File {
    if parent.is_empty() {
        root
    } else {
        &dirs[parent]
    }
}

fn open_inventory<'a>(
    root: &File,
    inventory: &'a Inventory,
    check: Check<'_>,
) -> Result<BTreeMap<&'a str, File>, OutputError> {
    let mut dirs = BTreeMap::new();
    for path in &inventory.directories {
        check()?;
        let (parent, name) = split(path);
        let dir = win::read_dir(payload(root, &dirs, parent), name)?;
        dirs.insert(path.as_str(), dir);
    }
    check_layout(root, &dirs, inventory, check)?;
    Ok(dirs)
}

fn check_layout(
    root: &File,
    dirs: &BTreeMap<&str, File>,
    inventory: &Inventory,
    check: Check<'_>,
) -> Result<(), OutputError> {
    let mut expected = BTreeMap::from([("", vec![(OsStr::new(manifest::NAME), false)])]);
    for path in &inventory.directories {
        let (parent, name) = split(path);
        expected.entry(parent).or_default().push((name, true));
    }
    for entry in &inventory.files {
        let (parent, name) = split(&entry.path);
        expected.entry(parent).or_default().push((name, false));
    }
    for (parent, mut names) in expected {
        check()?;
        names.sort_unstable();
        let mut actual = win::directory_entries(payload(root, dirs, parent), names.len())?;
        actual.sort_unstable();
        if actual.len() != names.len()
            || !actual
                .iter()
                .zip(names)
                .all(|((a, ad), (b, bd))| a == b && *ad == bd)
        {
            return Err(OutputError::InvalidPackage);
        }
    }
    Ok(())
}

fn transfer(
    mut reader: &File,
    mut writer: Option<&File>,
    entry: &Entry,
    check: Check<'_>,
) -> Result<(), OutputError> {
    if win::file_size(reader)? != entry.bytes {
        return Err(OutputError::InvalidPackage);
    }
    let mut hash = Sha256::new();
    let mut chunk = [0u8; 65536];
    let mut remaining = entry.bytes;
    while remaining != 0 {
        check()?;
        let count = remaining.min(chunk.len() as u64) as usize;
        let contents = &mut chunk[..count];
        reader.read_exact(contents)?;
        hash.update(&*contents);
        if let Some(target) = writer.as_mut() {
            target.write_all(contents)?;
        }
        remaining -= count as u64;
    }
    if format!("sha256:{:x}", hash.finalize()) != entry.sha256 {
        return Err(OutputError::InvalidPackage);
    }
    Ok(())
}

pub(super) fn read_back(root: &File, expected: &str, check: Check<'_>) -> Result<(), OutputError> {
    let (_manifest_guard, raw) = manifest_bytes(root, check)?;
    let inventory = manifest::parse(&raw, expected).map_err(|_| OutputError::InvalidPackage)?;
    let dirs = open_inventory(root, &inventory, check)?;
    let mut guards = Vec::new();
    for entry in &inventory.files {
        check()?;
        let (parent, name) = split(&entry.path);
        let file = win::read_file(payload(root, &dirs, parent), name)?;
        transfer(&file, None, entry, check)?;
        guards.push(file);
    }
    check_layout(root, &dirs, &inventory, check)
}

pub(super) struct Stage {
    root: File,
    pub(super) id: DirectoryId,
    // 先按创建顺序持有对象，失败时反向按句柄清理，避免同名路径替换。
    files: Vec<File>,
    dirs: BTreeMap<String, File>,
    owned_files: Vec<(String, DirectoryId)>,
    owned_dirs: BTreeMap<String, DirectoryId>,
    released: bool,
    keep: bool,
}

impl Stage {
    pub(super) fn new(
        parent: &File,
        source: &Path,
        expected: &str,
        check: Check<'_>,
    ) -> Result<Self, OutputError> {
        let source = win::bind_path(source, false)?;
        let source_root = source.last();
        let (_manifest_guard, raw) = manifest_bytes(source_root, check)?;
        let layout = manifest::parse(&raw, expected).map_err(|_| OutputError::InvalidPackage)?;
        let source_dirs = open_inventory(source_root, &layout, check)?;
        check()?;
        let suffix = super::hex(&win::random::<16>()?);
        let stage_name = format!("h5-stage-{suffix}");
        let root = win::create_dir(parent, OsStr::new(&stage_name))?;
        let id = match win::identity(&root, true) {
            Ok(id) => id,
            Err(err) => {
                win::delete_owned(&root);
                return Err(err);
            }
        };
        let mut stage = Self {
            root,
            id,
            files: Vec::new(),
            dirs: BTreeMap::new(),
            owned_files: Vec::new(),
            owned_dirs: BTreeMap::new(),
            released: false,
            keep: false,
        };
        stage.fill(source_root, &source_dirs, &layout, &raw, expected, check)?;
        check_layout(source_root, &source_dirs, &layout, check)?;
        Ok(stage)
    }

    fn parent(&self, path: &str) -> &File {
        if path.is_empty() {
            &self.root
        } else {
            &self.dirs[path]
        }
    }

    fn fill(
        &mut self,
        source: &File,
        source_dirs: &BTreeMap<&str, File>,
        layout: &Inventory,
        raw: &[u8],
        expected: &str,
        check: Check<'_>,
    ) -> Result<(), OutputError> {
        for path in &layout.directories {
            check()?;
            let (parent, name) = split(path);
            let file = win::create_dir(self.parent(parent), name)?;
            let id = win::identity(&file, true);
            self.dirs.insert(path.clone(), file);
            self.owned_dirs.insert(path.clone(), id?);
        }
        for entry in &layout.files {
            check()?;
            let (parent, name) = split(&entry.path);
            let src = win::read_file(payload(source, source_dirs, parent), name)?;
            let dst = win::create_file(self.parent(parent), name)?;
            self.files.push(dst);
            let mut dst = self.files.last().expect("created stage file");
            self.owned_files
                .push((entry.path.clone(), win::identity(dst, false)?));
            transfer(&src, Some(dst), entry, check)?;
            dst.sync_all()?;
            dst.seek(SeekFrom::Start(0))?;
            transfer(dst, None, entry, check)?;
        }
        let inventory = win::create_file(&self.root, OsStr::new(manifest::NAME))?;
        self.files.push(inventory);
        let mut inventory = self.files.last().expect("created inventory file");
        self.owned_files
            .push((manifest::NAME.into(), win::identity(inventory, false)?));
        inventory.write_all(raw)?;
        inventory.sync_all()?;
        inventory.seek(SeekFrom::Start(0))?;
        let entry = Entry {
            path: manifest::NAME.to_owned(),
            bytes: raw.len() as u64,
            sha256: expected.to_owned(),
        };
        transfer(inventory, None, &entry, check)?;
        let dirs = self
            .dirs
            .iter()
            .map(|(name, file)| Ok((name.as_str(), file.try_clone()?)))
            .collect::<Result<BTreeMap<_, _>, OutputError>>()?;
        check_layout(&self.root, &dirs, layout, check)?;
        for dir in dirs.values().rev() {
            win::flush_directory(dir)?;
        }
        win::flush_directory(&self.root)?;
        check()
    }

    pub(super) fn publish(&mut self, parent: &File, leaf: &str) -> Result<(), OutputError> {
        // NTFS 拒绝改名仍有开启后代的目录。继续钉住根对象，释放后代后立刻提交。
        // 提交失败只按原 ID 重新取得下级对象用于清理，成功后再次全量读回。
        self.released = true;
        self.files.clear();
        self.dirs.clear();
        win::rename_no_replace(&self.root, parent, leaf)?;
        self.keep = true;
        Ok(())
    }

    fn remove_recorded(&self, path: &str, id: &DirectoryId, directory: bool) {
        let (parent, name) = split(path);
        let mut ancestors = Vec::new();
        let mut current = &self.root;
        if !parent.is_empty() {
            for prefix_end in parent
                .match_indices('/')
                .map(|(i, _)| i)
                .chain([parent.len()])
            {
                let prefix = &parent[..prefix_end];
                let Ok(next) = win::read_dir(current, split(prefix).1) else {
                    return;
                };
                if win::identity(&next, true).ok().as_ref() != self.owned_dirs.get(prefix) {
                    return;
                }
                ancestors.push(next);
                current = ancestors.last().expect("opened directory");
            }
        }
        if let Ok(file) = win::open_owned(current, name, directory)
            && win::identity(&file, directory).ok().as_ref() == Some(id)
        {
            win::delete_owned(&file);
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        if self.released {
            for (path, id) in self.owned_files.iter().rev() {
                self.remove_recorded(path, id, false);
            }
            for (path, id) in self.owned_dirs.iter().rev() {
                self.remove_recorded(path, id, true);
            }
        }
        while let Some(file) = self.files.pop() {
            win::delete_owned(&file);
        }
        while let Some((_, dir)) = self.dirs.pop_last() {
            win::delete_owned(&dir);
        }
        win::delete_owned(&self.root);
    }
}
