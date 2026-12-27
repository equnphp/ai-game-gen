//! 每个工程分支拥有独立的玩法版本簿。模型只写候选，提交时重新核对所见版本。
use super::{AdventureWorld, recipe::Recipe, slot_store::SlotStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
const BAD: &str = "ADVENTURE_BOOK_INVALID";
const STALE: &str = "ADVENTURE_BOOK_CHANGED";
const FORMAT: &str = "gg-adventure-book/1";
fn sha(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edition {
    pub revision: u64,
    pub recipe: Recipe,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain: Option<super::Atlas>,
    pub snapshot: String,
    pub proposal: Option<uuid::Uuid>,
    pub groups: [bool; 6],
    pub parent: u64,
}
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Book {
    format: String,
    key: String,
    pub versions: Vec<Edition>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Seal {
    data: String,
    digest: String,
}
impl Book {
    fn read(store: &SlotStore, key: &str) -> Result<Self, &'static str> {
        let mut best = None;
        let mut present = false;
        for parity in 0..=1 {
            let Some(bytes) = store.read(parity)? else {
                continue;
            };
            present = true;
            let Ok(env) = serde_json::from_slice::<Seal>(&bytes) else {
                continue;
            };
            if sha(env.data.as_bytes()) != env.digest {
                continue;
            }
            let Ok(book) = serde_json::from_str::<Book>(&env.data) else {
                continue;
            };
            if book.format != FORMAT || book.key != key {
                return Err(BAD);
            }
            if book.versions.is_empty()
                || book.versions.len() % 2 != parity
                || book.versions.iter().enumerate().any(|(i, v)| {
                    v.revision != i as u64 + 1
                        || v.parent >= v.revision
                        || v.snapshot.is_empty()
                        || v.recipe.validate().is_err()
                })
            {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|old: &Book| book.versions.len() > old.versions.len())
            {
                best = Some(book)
            }
        }
        match best {
            Some(b) => Ok(b),
            None if !present => Ok(Self {
                format: FORMAT.into(),
                key: key.into(),
                versions: vec![],
            }),
            _ => Err(BAD),
        }
    }
    pub fn open(root: &Path, project: &str, branch: &str) -> Result<Self, &'static str> {
        if project.is_empty() || branch.is_empty() {
            return Err(BAD);
        }
        let key = sha(&serde_json::to_vec(&(FORMAT, project, branch)).map_err(|_| BAD)?);
        Self::read(&SlotStore::open(root, &key)?, &key)
    }
    pub fn identity(&self, ver: &Edition) -> Result<String, &'static str> {
        Ok(sha(&serde_json::to_vec(&(&self.key, ver)).map_err(|_| BAD)?))
    }
    pub fn append(&mut self, root: &Path, ver: Edition) -> Result<(), &'static str> {
        ver.recipe.validate()?;
        if ver.snapshot.is_empty()
            || ver.revision != self.versions.len() as u64 + 1
            || ver.parent >= ver.revision
        {
            return Err(STALE);
        }
        let identity = self.identity(&ver)?;
        AdventureWorld::open_on(None, &identity, &ver.recipe, ver.terrain.as_ref())?;
        let store = SlotStore::open(root, &self.key)?;
        let mut next = Self::read(&store, &self.key)?;
        if next.versions != self.versions {
            return Err(STALE);
        }
        next.versions.push(ver);
        let data = serde_json::to_string(&next).map_err(|_| BAD)?;
        let bytes = serde_json::to_vec(&Seal {
            digest: sha(data.as_bytes()),
            data,
        })
        .map_err(|_| BAD)?;
        store.replace(next.versions.len() % 2, &bytes)?;
        let check = Self::read(&store, &self.key)?;
        if check.versions != next.versions {
            return Err(BAD);
        }
        *self = check;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projects_and_concurrent_edit() {
        let root = crate::motion_snapshot::resume_tests::TempRoot::new();
        let open = || Book::open(&root.0, "a", "blue").unwrap();
        let mut a = open();
        let mut stale = open();
        let ver = Edition {
            revision: 1,
            terrain: None,
            parent: 0,
            recipe: Recipe::default(),
            snapshot: "s".into(),
            proposal: None,
            groups: [false; 6],
        };
        a.append(&root.0, ver.clone()).unwrap();
        assert_eq!(stale.append(&root.0, ver.clone()), Err(STALE));
        assert!(open().versions == vec![ver]);
        assert!(
            Book::open(&root.0, "a", "green")
                .unwrap()
                .versions
                .is_empty()
        );
        assert!(
            Book::open(&root.0, "b", "blue")
                .unwrap()
                .versions
                .is_empty()
        );
    }
}
