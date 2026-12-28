//! 主对话单写库。只在专用线程使用已安装 Core 的 SQLite，永不创建或修改工程库。
use super::*;
use crate::{
    core_host::CoreHost,
    job_store::{
        digest,
        journal::{directory_lease, node, only},
        need, now,
        sqlite::{Sqlite, SqliteApi},
        uuid_text,
    },
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
};

const APP: i64 = 0x4747444c;
const DDL:&str="
CREATE TABLE owner(singleton INTEGER PRIMARY KEY CHECK(singleton=1), id TEXT NOT NULL UNIQUE) STRICT;
CREATE TABLE draft(id TEXT PRIMARY KEY, rev INTEGER NOT NULL CHECK(rev>=1), text TEXT NOT NULL,
 consumed_by TEXT UNIQUE, modified INTEGER NOT NULL) STRICT;
CREATE UNIQUE INDEX one_new ON draft((1)) WHERE consumed_by IS NULL;
CREATE TABLE project(owner TEXT NOT NULL REFERENCES owner(id), project TEXT PRIMARY KEY,
 conversation TEXT NOT NULL UNIQUE, name TEXT NOT NULL, shell INTEGER NOT NULL CHECK(shell IN(0,1)),
 version INTEGER NOT NULL, modified INTEGER NOT NULL, UNIQUE(owner,project)) STRICT;
CREATE TABLE entry(id TEXT PRIMARY KEY, conversation TEXT NOT NULL REFERENCES project(conversation),
 purpose TEXT NOT NULL, target TEXT NOT NULL, text TEXT NOT NULL, version INTEGER NOT NULL,
 UNIQUE(conversation,purpose,target)) STRICT;
CREATE TABLE turn(id TEXT PRIMARY KEY, conversation TEXT NOT NULL REFERENCES project(conversation),
 seq INTEGER NOT NULL, status TEXT NOT NULL, origin TEXT UNIQUE, base TEXT, UNIQUE(conversation,seq)) STRICT;
CREATE TABLE message(id TEXT PRIMARY KEY, turn TEXT NOT NULL REFERENCES turn(id), role TEXT NOT NULL,
 body TEXT NOT NULL, UNIQUE(turn,role)) STRICT;
CREATE TABLE queue(id TEXT PRIMARY KEY, conversation TEXT NOT NULL REFERENCES project(conversation), seq INTEGER NOT NULL, body TEXT NOT NULL, cancelled INTEGER NOT NULL DEFAULT 0 CHECK(cancelled IN(0,1)),
 UNIQUE(conversation,seq)) STRICT;
CREATE TABLE receipt(op TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, project TEXT, version INTEGER NOT NULL) STRICT;";
pub(super) struct Store {
    db: Sqlite,
    owner: String,
    _lease: fs::File,
    _lock: fs::File,
}

fn string(v: &Value) -> Result<String> {
    v.as_str().map(str::to_owned).ok_or_else(|| STORAGE.into())
}
fn integer(v: &Value) -> Result<i64> {
    v.as_i64().ok_or_else(|| STORAGE.into())
}
fn uid(v: &Value) -> Result<Uuid> {
    let s = string(v)?;
    need(uuid_text(&s), SCOPE)?;
    Uuid::parse_str(&s).map_err(|_| SCOPE.into())
}
fn check_file(path: &Path) -> Result<bool> {
    if !node(path, false)? {
        return Ok(false);
    }
    need(
        fs::symlink_metadata(path).is_ok_and(|m| m.nlink() == 1),
        STORAGE,
    )?;
    Ok(true)
}
fn text_limit(s: &str) -> Result<()> {
    need(s.len() <= 65536 && !s.contains('\0'), "DIALOGUE_LIMIT")
}
impl Record {
    fn check(&self) -> Result<()> {
        text_limit(&self.user)?;
        text_limit(&self.answer)?;
        need(
            !self.user.trim().is_empty()
                && !self.answer.trim().is_empty()
                && !self.session.is_nil()
                && self.hash.strip_prefix("sha256:").is_some_and(|v| {
                    v.len() == 64
                        && v.bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                }),
            SCOPE,
        )
    }
}
impl Store {
    pub(super) fn open(core: &CoreHost, base: &Path, create: bool) -> Result<Option<Self>> {
        let mut dir = base.to_owned();
        for leaf in ["project-dialogue", "v1"] {
            dir.push(leaf);
            if !node(&dir, true)? {
                if !create {
                    return Ok(None);
                }
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&dir)
                    .map_err(|_| STORAGE)?;
            }
        }
        let lease = directory_lease(&dir)?;
        let path = dir.join("dialogue.sqlite");
        let exists = check_file(&path)?;
        if !exists && node(&dir.join("writer.lock"), false)? {
            return Err("HISTORY_GAP".into());
        }
        if !exists && !create {
            return Ok(None);
        }
        // 租约仅覆盖本目录，OpenCode 的身份库和项目 Core 使用自己的锁。
        let lock_path = dir.join("writer.lock");
        if check_file(&lock_path)? && !exists {
            return Err("HISTORY_GAP".into());
        }
        let lock = fs::OpenOptions::new()
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(|_| STORAGE)?;
        lock.try_lock().map_err(|_| "DIALOGUE_BUSY")?;
        for ext in ["-journal", "-wal", "-shm"] {
            let present = check_file(&dir.join(format!("dialogue.sqlite{ext}")))?;
            need(!present || exists && ext == "-journal", STORAGE)?;
        }
        let db = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider()?)?,
            &path,
            !exists,
            false,
        )?;
        db.exec("PRAGMA foreign_keys=ON;PRAGMA synchronous=FULL;")?;
        if !exists {
            db.exec("PRAGMA journal_mode=DELETE;")?;
            db.transaction(|db| {
                need(
                    only(db, "PRAGMA application_id", &[])? == 0
                        && only(db, "PRAGMA user_version", &[])? == 0
                        && only(db, "SELECT count(*) FROM sqlite_schema", &[])? == 0,
                    STORAGE,
                )?;
                db.exec(DDL)?;
                db.exec(&format!(
                    "PRAGMA application_id={APP};PRAGMA user_version=1;"
                ))?;
                db.run("INSERT INTO owner VALUES(1,?)", &[json!(Uuid::new_v4())])
            })?;
        }
        need(
            only(&db, "PRAGMA application_id", &[])? == APP
                && only(&db, "PRAGMA user_version", &[])? == 1
                && only(&db, "PRAGMA journal_mode", &[])? == "delete"
                && only(&db, "PRAGMA foreign_keys", &[])? == 1,
            STORAGE,
        )?;
        let owner = uid(&only(&db, "SELECT id FROM owner WHERE singleton=1", &[])?)?.to_string();
        need(
            only(
                &db,
                "SELECT count(*) FROM project WHERE owner<>?",
                &[json!(owner)],
            )? == 0,
            SCOPE,
        )?;
        Ok(Some(Self {
            db,
            owner,
            _lease: lease,
            _lock: lock,
        }))
    }
    pub(super) fn history(&self, key: Query) -> Result<Page> {
        let offset = i64::try_from(key.offset).map_err(|_| SCOPE)?;
        need(
            key.ceiling > 0 && offset < key.ceiling && key.offset % history::SIZE == 0,
            SCOPE,
        )?;
        // 左连接使缺了任意一侧正文的损坏轮次可见并报错，不能静默跳过。
        let rows=self.db.query(
            "SELECT t.origin,t.base,u.body,a.body FROM turn t JOIN project p ON p.conversation=t.conversation LEFT JOIN message u ON u.turn=t.id AND u.role='user' LEFT JOIN message a ON a.turn=t.id AND a.role='assistant' WHERE p.owner=? AND p.project=? AND p.conversation=? AND p.version>=? AND t.seq<=? AND t.status='readback' ORDER BY t.seq DESC LIMIT ? OFFSET ?",
            &[json!(self.owner),json!(key.project),json!(key.conversation),json!(key.ceiling),json!(key.ceiling),json!(history::SIZE+1),json!(offset)])?;
        let older = rows.len() > history::SIZE;
        let mut records = Vec::new();
        for r in rows.iter().take(history::SIZE) {
            let (session, hash): (Uuid, String) =
                serde_json::from_str(&string(&r[1])?).map_err(|_| STORAGE)?;
            let record = Record {
                request: uid(&r[0])?,
                session,
                hash,
                user: string(&r[2])?,
                answer: string(&r[3])?,
            };
            record.check()?;
            records.push(record);
        }
        need(offset == 0 || !records.is_empty(), "HISTORY_GAP")?;
        records.reverse();
        Ok(Page {
            key,
            records,
            older,
        })
    }
    pub(super) fn load(&self) -> Result<Index> {
        let mut index = Index::default();
        let d = self.db.query(
            "SELECT id,rev,text FROM draft WHERE consumed_by IS NULL",
            &[],
        )?;
        if let [r] = d.as_slice() {
            index.first = Some(NewDraft {
                id: uid(&r[0])?,
                rev: integer(&r[1])?,
                text: string(&r[2])?,
            });
        }
        let rows=self.db.query("SELECT project,conversation,name,shell,version,modified,COALESCE((SELECT text FROM entry WHERE conversation=p.conversation AND purpose='next' AND target='root'),''),COALESCE((SELECT body FROM turn t JOIN message m ON t.id=m.turn WHERE t.conversation=p.conversation AND role='user' ORDER BY t.seq DESC LIMIT 1),'') FROM project p WHERE owner=? ORDER BY modified DESC",&[json!(self.owner)])?;
        for r in rows {
            let project = uid(&r[0])?;
            let conversation = uid(&r[1])?;
            let version = integer(&r[4])?;
            let recent = self
                .history(Query {
                    project,
                    conversation,
                    ceiling: version,
                    offset: 0,
                })?
                .records;
            index.items.insert(
                project,
                Item {
                    project,
                    conversation,
                    name: string(&r[2])?,
                    shell: integer(&r[3])? == 1,
                    version,
                    modified: integer(&r[5])?,
                    draft: string(&r[6])?,
                    first: string(&r[7])?,
                    queue: Vec::new(),
                    recent,
                },
            );
        }
        let queued=self.db.query("SELECT p.project,q.id,q.body FROM queue q JOIN project p ON p.conversation=q.conversation WHERE owner=? AND q.cancelled=0 ORDER BY q.seq",&[json!(self.owner)])?;
        for r in queued {
            index
                .items
                .get_mut(&uid(&r[0])?)
                .ok_or(SCOPE)?
                .queue
                .push((uid(&r[1])?, string(&r[2])?));
        }
        Ok(index)
    }

    pub(super) fn apply(&self, cmd: &Command) -> Result<()> {
        let value = serde_json::to_value(cmd).map_err(|_| STORAGE)?;
        let fingerprint = digest(&serde_json::to_vec(&value).map_err(|_| STORAGE)?);
        let op = json!(cmd.op);
        let now = json!(now());
        let version = json!(cmd.version.checked_add(1).ok_or(STORAGE)?);
        self.db.transaction(|db|{
            let receipt=db.query("SELECT fingerprint FROM receipt WHERE op=?",&[op.clone()])?;
            if let [row]=receipt.as_slice(){return need(row[0]==fingerprint,"IDEMPOTENCY_CONFLICT");}
            let project=json!(cmd.project);
            let conv=json!(cmd.conversation);
            let old=json!(cmd.version);
            let owner=json!(self.owner);
            if let Change::Record(record)=&cmd.change {
                record.check()?;
                let origin=db.query("SELECT conversation,base FROM turn WHERE origin=? AND status='readback'",&[json!(record.request)])?;
                if let [r]=origin.as_slice() {
                    let stored:(Uuid,String)=serde_json::from_str(&string(&r[1])?).map_err(|_|STORAGE)?;
                    need(r[0]==conv && stored.0==record.session && stored.1==record.hash,"HISTORY_GAP")?;
                    need(only(db,"SELECT count(*) FROM project WHERE owner=? AND project=? AND conversation=?",&[owner,project.clone(),conv])?==1,SCOPE)?;
                    return db.run("INSERT INTO receipt VALUES(?,?,?,?)",&[op.clone(),json!(fingerprint),project,old]);
                }
            }
            match &cmd.change{
                Change::First{id,text}=>{
                    text_limit(text)?;
                    if cmd.version==0 {
                        db.run("INSERT INTO draft VALUES(?,1,?,NULL,?)",&[json!(id),json!(text),now])?;
                    }else{
                        db.run("UPDATE draft SET text=?,rev=rev+1,modified=? WHERE id=? AND rev=? AND consumed_by IS NULL",&[json!(text),now,json!(id),old])?;
                        changed(db)?;
                    }
                }
                Change::Create{draft,title}=>{
                    let body=only(db,"SELECT text FROM draft WHERE id=? AND rev=? AND consumed_by IS NULL",&[json!(draft),old.clone()])?;
                    need(!string(&body)?.trim().is_empty()&&!title.trim().is_empty(),"STALE")?;
                    db.run("UPDATE draft SET consumed_by=? WHERE id=? AND rev=? AND consumed_by IS NULL",&[op.clone(),json!(draft),old])?;
                    changed(db)?;
                    db.run("INSERT INTO project VALUES(?,?,?,?,1,1,?)",&[owner,project.clone(),conv.clone(),json!(title),now])?;
                    db.run("INSERT INTO turn VALUES(?,?,1,'awaiting_grant',?,NULL)",&[op.clone(),conv.clone(),op.clone()])?;
                    db.run("INSERT INTO message VALUES(?,?,'user',?)",&[json!(Uuid::new_v4()),op.clone(),body])?;
                }
                Change::Bind{name}=>{
                    need(cmd.version==0,SCOPE)?;
                    db.run("INSERT INTO project VALUES(?,?,?,?,0,1,?)",&[owner,project.clone(),conv.clone(),json!(name),now])?;
                }
                change=>{
                    db.run("UPDATE project SET version=version+1,modified=? WHERE owner=? AND project=? AND conversation=? AND version=?",&[now,owner,project.clone(),conv.clone(),old])?;
                    changed(db)?;
                    match change{
                        Change::Record(record)=>{
                            let base=json!(serde_json::to_string(&(record.session,&record.hash)).map_err(|_|STORAGE)?);
                            db.run("INSERT INTO turn VALUES(?,?,?,'readback',?,?)",&[op.clone(),conv.clone(),version.clone(),json!(record.request),base])?;
                            for (role,text) in [("user",&record.user),("assistant",&record.answer)]{
                                db.run("INSERT INTO message VALUES(?,?,?,?)",&[json!(Uuid::new_v4()),op.clone(),json!(role),json!(text)])?;
                            }
                        }
                        Change::Next(text)=>save_next(db,&conv,text,&version)?,
                        Change::Enqueue(text)=>{
                            text_limit(text)?;
                            need(!text.trim().is_empty(),"DIALOGUE_EMPTY")?;
                            let count=integer(&only(db,"SELECT count(*) FROM queue WHERE conversation=? AND cancelled=0",&[conv.clone()])?)?;
                            need(count<64,"DIALOGUE_QUEUE_FULL")?;
                            db.run("INSERT INTO queue(id,conversation,seq,body) VALUES(?,?,?,?)",&[op.clone(),conv.clone(),version.clone(),json!(text)])?;
                            save_next(db,&conv,"",&version)?;
                        }
                        Change::Remove{item,edit}=>{
                            let body=only(db,"SELECT body FROM queue WHERE conversation=? AND id=? AND cancelled=0",&[conv.clone(),json!(item)])?;
                            if *edit{
                                need(only(db,"SELECT count(*) FROM entry WHERE conversation=? AND purpose='next' AND target='root' AND text<>''",&[conv.clone()])?==0,"DRAFT_OCCUPIED")?;
                                save_next(db,&conv,&string(&body)?,&version)?;
                            }
                            db.run("UPDATE queue SET cancelled=1 WHERE conversation=? AND id=? AND cancelled=0",&[conv.clone(),json!(item)])?;
                            changed(db)?;
                        }
                        _=>return Err(SCOPE.into())
                    }
                }
            }
            let receipt_version=if matches!(cmd.change,Change::Create{..}){json!(1)}else{version};
            db.run("INSERT INTO receipt VALUES(?,?,?,?)",&[op.clone(),json!(fingerprint),project,receipt_version])
        }).or_else(|err|{
            // COMMIT 返回异常不能推出未提交，仅查同号，绝不改号再建。
            if err=="JOB_STORE_COMMIT_UNKNOWN"&&only(&self.db,"SELECT fingerprint FROM receipt WHERE op=?",&[op])?==fingerprint{Ok(())}else{Err(err)}
        })
    }
}
fn changed(db: &Sqlite) -> Result<()> {
    need(only(db, "SELECT changes()", &[])? == 1, "STALE")
}
fn save_next(db: &Sqlite, conv: &Value, text: &str, version: &Value) -> Result<()> {
    text_limit(text)?;
    db.run("INSERT INTO entry VALUES(?,?,'next','root',?,?) ON CONFLICT(conversation,purpose,target) DO UPDATE SET text=excluded.text,version=excluded.version",&[json!(Uuid::new_v4()),conv.clone(),json!(text),version.clone()])
}
