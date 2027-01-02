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
struct MemoryCache {
    latest_page: Query,
    tail: Uuid,
    earlier: Vec<String>,
    play: Option<(Uuid, Query)>,
    // 页号随原号保留，不缓存原始正文；下一次装载重新绑定版本上界。
    play_offsets: BTreeMap<Uuid, usize>,
    count: usize,
}
pub(super) struct Store {
    db: Sqlite,
    owner: String,
    // 只在已有轮次发生变化时重建，输入框每次落盘不应重新扫描历史。
    memory: std::cell::RefCell<BTreeMap<(Uuid, Uuid), MemoryCache>>,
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
            memory: Default::default(),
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
            "SELECT t.origin,t.base,u.body,a.body,e.text,g.text FROM turn t LEFT JOIN entry g ON g.conversation=t.conversation AND g.purpose='authorization' AND g.target=t.origin LEFT JOIN entry e ON e.conversation=t.conversation AND e.purpose='pair_receipt' AND e.target=t.origin JOIN project p ON p.conversation=t.conversation LEFT JOIN message u ON u.turn=t.id AND u.role='user' LEFT JOIN message a ON a.turn=t.id AND a.role='assistant' WHERE p.owner=? AND p.project=? AND p.conversation=? AND p.version>=? AND t.seq<=? AND t.status='readback' ORDER BY t.seq DESC LIMIT ? OFFSET ?",
            &[json!(self.owner),json!(key.project),json!(key.conversation),json!(key.ceiling),json!(key.ceiling),json!(history::SIZE+1),json!(offset)])?;
        let older = rows.len() > history::SIZE;
        let mut records = Vec::new();
        for r in rows.iter().take(history::SIZE) {
            let (session, hash): (Uuid, String) =
                serde_json::from_str(&string(&r[1])?).map_err(|_| STORAGE)?;
            // 依据只从该轮授权时的实际内容还原，不能拿今天的最近消息推断过去发了什么。
            let mut context = Vec::new();
            let mut decision = false;
            let record = Record {
                request: uid(&r[0])?,
                session,
                hash: hash.clone(),
                user: string(&r[2])?,
                answer: string(&r[3])?,
                delivery: if session == key.conversation {
                    let receipt: pair::Receipt =
                        serde_json::from_str(&string(&r[4])?).map_err(|_| STORAGE)?;
                    let grant: pair::Plan =
                        serde_json::from_str(&string(&r[5])?).map_err(|_| STORAGE)?;
                    need(
                        grant.project == key.project
                            && grant.conversation == key.conversation
                            && grant.input() == string(&r[2])?,
                        SCOPE,
                    )?;
                    receipt.check(&grant)?;
                    decision = grant.first || grant.answering;
                    for source in grant.wire["items"].as_array().ok_or(STORAGE)? {
                        context.push(string(&source["text"])?);
                    }
                    let body = receipt.archived(uid(&r[0])?, &string(&r[3])?)?;
                    need(receipt.result_hash()? == hash, SCOPE)?;
                    Some(body)
                } else {
                    None
                },
                context,
                decision,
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
        let rows=self.db.query("SELECT project,conversation,name,shell,version,modified,COALESCE((SELECT text FROM entry WHERE conversation=p.conversation AND purpose='next' AND target='root'),''),COALESCE((SELECT body FROM turn t JOIN message m ON t.id=m.turn WHERE t.conversation=p.conversation AND role='user' ORDER BY t.seq ASC LIMIT 1),'') FROM project p WHERE owner=? ORDER BY modified DESC",&[json!(self.owner)])?;
        for r in rows {
            let project = uid(&r[0])?;
            let conversation = uid(&r[1])?;
            let version = integer(&r[4])?;
            let page = self.history(Query {
                project,
                conversation,
                ceiling: version,
                offset: 0,
            })?;
            let mut pair = pair_state(&self.db, conversation, project)?;
            // 最近页最多 30 条。复用原有历史核对及缓存，旧制作回合翻出最近页后仍不能被初始模板替换。
            let mut latest_play = page.latest_play();
            let mut play_offsets: BTreeMap<Uuid, usize> = page.plays()
                .map(|(request, key)| (request, key.offset)).collect();
            pair.completed_turns = page.records.len();
            if page.older {
                let tail = page.records.last().ok_or(STORAGE)?.request;
                let mut cache = self.memory.borrow_mut();
                let scope = (project, conversation);
                if cache
                    .get(&scope)
                    .is_none_or(|saved| saved.tail != tail
                        || saved.latest_page.rebase(page.key).is_none()
                        || saved.play.is_some_and(|(_, key)| key.rebase(page.key).is_none()))
                {
                    // 逐页核对原授权、回执与用户原文，内存只保留首句和较新的不同决定。
                    let mut window = memory::Window::default();
                    let mut skip = 4usize;
                    let mut consume = |part: &Page| {
                        for row in part
                            .records
                            .iter()
                            .rev()
                            .filter(|r| r.session == conversation)
                        {
                            if skip > 0 {
                                skip -= 1;
                            } else {
                                window.push(conversation, row);
                            }
                        }
                    };
                    consume(&page);
                    let mut next = page.adjacent(true);
                    while let Some(query) = next {
                        let part = self.history(query)?;
                        latest_play = latest_play.or_else(|| part.latest_play());
                        play_offsets.extend(part.plays().map(|(request, key)| (request, key.offset)));
                        pair.completed_turns += part.records.len();
                        consume(&part);
                        next = part.adjacent(true);
                    }
                    cache.insert(scope, MemoryCache {
                        latest_page: page.key, tail, earlier: window.finish(),
                        play: latest_play, play_offsets: play_offsets.clone(), count: pair.completed_turns,
                    });
                }
                if let Some(saved) = cache.get(&scope) {
                    pair.earlier = Some(saved.earlier.clone());
                    latest_play = saved.play.and_then(|(request, key)|
                        key.rebase(page.key).map(|key| (request, key)));
                    play_offsets.clone_from(&saved.play_offsets);
                    pair.completed_turns = saved.count;
                }
            }
            pair.latest_play = latest_play.map(|(request, _)| request);
            pair.latest_play_page = latest_play.map(|(_, key)| key);
            // 页键必须在当前已核对的工程、会话与版本上界内。
            for (request, offset) in play_offsets {
                let key = Query { offset, ..page.key };
                need(offset % history::SIZE == 0
                    && i64::try_from(offset).is_ok_and(|n| n < key.ceiling), SCOPE)?;
                pair.play_pages.insert(request, key);
            }
            let recent = page.records;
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
                    pair,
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
                        Change::StartTemplate(template)=>{
                            // 单独校验纯本地入口。不能抢占未对账的请求、提案或另一条建档意图。
                            let state=pair_state(db,uid(&conv)?,uid(&project)?)?;
                            need(only(db,"SELECT shell FROM project WHERE conversation=?",&[conv.clone()])?==1
                                && state.intent.is_none() && state.pending.is_none() && state.last_id.is_none()
                                && state.template.is_none() && template.branch.is_none()
                                && template.validate(uid(&project)?), SCOPE)?;
                            save_data(db,&conv,"template","initial",&json!(template),&version)?;
                            save_data(db,&conv,"materialize","intent",&json!(template.intent),&version)?;
                        }
                        Change::Reserve(intent)=>{
                            let state=pair_state(db,uid(&conv)?,uid(&project)?)?;
                            need(only(db,"SELECT shell FROM project WHERE conversation=?",&[conv.clone()])?==1
                                && state.intent.is_none() && state.pending.is_none()
                                && state.last_id==Some(intent.origin) && state.last.as_ref().is_some_and(|v|v["kind"]=="plan")
                                && matches!(intent.mode.as_str(),"2d"|"2.5d"|"3d"),SCOPE)?;
                            save_data(db,&conv,"materialize","intent",&json!(intent),&version)?;
                        }
                        Change::Joined{request,branch,settings,scene}=>{
                            // 恢复时必须回读同一对根文档。标题相同或目录存在均不能证明工程归属。
                            let state=pair_state(db,uid(&conv)?,uid(&project)?)?;
                            let intent=state.intent.ok_or(SCOPE)?;
                            if let Some(mut template)=state.template {
                                need(template.branch.is_none() && json!(template.intent)==json!(intent),SCOPE)?;
                                template.branch=Some(*branch);
                                save_data(db,&conv,"template","initial",&json!(template),&version)?;
                            }
                            need(intent.request==*request && intent.settings==*settings && intent.scene==*scene && !branch.is_nil(),SCOPE)?;
                            db.run("UPDATE project SET shell=0 WHERE project=? AND conversation=? AND shell=1",&[project.clone(),conv.clone()])?;
                            changed(db)?;
                            save_data(db,&conv,"materialize","bound",&json!([intent,branch]),&version)?;
                            save_data(db,&conv,"materialize","intent",&Value::Null,&version)?;
                        }
                        Change::Answers(target,texts)=>{
                            let state=pair_state(db,uid(&conv)?,uid(&project)?)?;
                            need(state.pending.is_none()&&state.last_id==Some(*target)&&state.has_questions(),SCOPE)?;
                            need(texts.len()<=4&&texts.iter().all(|s|text_limit(s).is_ok()),SCOPE)?;
                            save_data(db,&conv,"answer",&target.to_string(),&json!(texts),&version)?;
                        }
                        Change::Grant(plan)=>{
                            need(json!(plan.project)==project && json!(plan.conversation)==conv && cmd.version==plan.version,SCOPE)?;
                            let state=pair_state(db,plan.conversation,plan.project)?;
                            need(state.pending.is_none() && state.intent.is_none() && state.last_id==plan.previous,"STALE")?;
                            let source=if plan.answering{json!(state.response()?)}else if plan.first {
                                only(db,"SELECT m.body FROM turn t JOIN message m ON t.id=m.turn WHERE t.conversation=? AND t.seq=1 AND t.status='awaiting_grant' AND m.role='user'",&[conv.clone()])?
                            }else{
                                only(db,"SELECT text FROM entry WHERE conversation=? AND purpose='next' AND target='root'",&[conv.clone()])?
                            };
                            need(source==plan.input(),"STALE")?;
                            if !plan.first && !plan.answering {save_next(db,&conv,"",&version)?;}
                            save_data(db,&conv,"authorization",&plan.request.to_string(),&json!(plan),&version)?;
                            save_data(db,&conv,"outbox","active",&json!(plan),&version)?;
                            save_data(db,&conv,"failure","active",&Value::Null,&version)?;
                            save_data(db,&conv,"cancelled","active",&Value::Null,&version)?;
                            save_data(db,&conv,"closed_unknown","active",&Value::Null,&version)?;
                        }
                        Change::Finish(receipt)|Change::CloseUnknown(receipt)=>{
                            let state=pair_state(db,uid(&conv)?,uid(&project)?)?;
                            let p=state.pending.ok_or(SCOPE)?;
                            receipt.check_finish(&p,matches!(change,Change::CloseUnknown(_)))?;
                            save_data(db,&conv,"pair_receipt",&p.request.to_string(),&json!(receipt),&version)?;
                            if receipt.status=="succeeded" {
                                let body=receipt.body()?;
                                let answer=pair::visible(&body);
                                let base=json!(serde_json::to_string(&(p.conversation,receipt.result_hash()?)).map_err(|_|STORAGE)?);
                                let turn=if p.first{
                                    let id=only(db,"SELECT id FROM turn WHERE conversation=? AND seq=1 AND status='awaiting_grant'",&[conv.clone()])?;
                                    db.run("UPDATE turn SET origin=?,status='readback',base=? WHERE id=? AND conversation=? AND status='awaiting_grant'",&[json!(p.request),base,id.clone(),conv.clone()])?;
                                    changed(db)?;
                                    id
                                }else{
                                    db.run("INSERT INTO turn VALUES(?,?,?,'readback',?,?)",&[op.clone(),conv.clone(),version.clone(),json!(p.request),base])?;
                                    db.run("INSERT INTO message VALUES(?,?,'user',?)",&[json!(Uuid::new_v4()),op.clone(),json!(p.input())])?;
                                    op.clone()
                                };
                                db.run("INSERT INTO message VALUES(?,?,'assistant',?)",&[json!(Uuid::new_v4()),turn,json!(answer)])?;
                                save_data(db,&conv,"delivery","current",&json!([p.request,body]),&version)?;
                            }else{
                                // 失败后只恢复原文，绝不覆盖在途的新输入，不因联网自动重发。
                                save_data(db,&conv,"failure","active",&json!(p.input()),&version)?;
                                save_data(db,&conv,"cancelled","active",&json!(receipt.status=="cancelled"),&version)?;
                                save_data(db,&conv,"closed_unknown","active",&json!(receipt.status=="unknown"),&version)?;
                                save_data(db,&conv,"invalid","active",&json!(receipt.output_tokens.is_some()),&version)?;
                                if !p.first && !p.answering && only(db,"SELECT count(*) FROM entry WHERE conversation=? AND purpose='next' AND target='root' AND text<>''",&[conv.clone()])?==0{
                                    save_next(db,&conv,p.input(),&version)?;
                                }
                            }
                            save_data(db,&conv,"outbox","active",&Value::Null,&version)?;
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

// 主库的 entry 已有 (conversation,purpose,target) 唯一约束。旧版记录不需要重写。
fn save_data(
    db: &Sqlite,
    conv: &Value,
    purpose: &str,
    target: &str,
    data: &Value,
    version: &Value,
) -> Result<()> {
    db.run("INSERT INTO entry VALUES(?,?,?,?,?,?) ON CONFLICT(conversation,purpose,target) DO UPDATE SET text=excluded.text,version=excluded.version",
        &[json!(Uuid::new_v4()),conv.clone(),json!(purpose),json!(target),json!(data.to_string()),version.clone()])
}
fn pair_state(db: &Sqlite, conversation: Uuid, project: Uuid) -> Result<pair::State> {
    let mut state = pair::State::default();
    for row in db.query("SELECT purpose,text FROM entry WHERE conversation=? AND ((purpose IN ('outbox','failure','invalid','cancelled','closed_unknown') AND target='active') OR (purpose='delivery' AND target='current') OR (purpose='materialize' AND target='intent') OR (purpose='template' AND target='initial'))",&[json!(conversation)])?{
        let raw=row[1].as_str().ok_or(STORAGE)?;
        if raw=="null"{continue}
        match row[0].as_str(){
            Some("outbox")=>{
                let p:pair::Plan=serde_json::from_str(raw).map_err(|_|STORAGE)?;
                need(p.project==project&&p.conversation==conversation,SCOPE)?;
                state.pending=Some(p);
            },
            Some("template")=>{
                let template:Box<pair::Template>=serde_json::from_str(raw).map_err(|_|STORAGE)?;
                need(template.validate(project),SCOPE)?;
                state.template=Some(template);
            }
            Some("materialize")=>state.intent=Some(serde_json::from_str(raw).map_err(|_|STORAGE)?),
            Some("cancelled")=>state.cancelled=raw=="true",
            Some("closed_unknown")=>state.closed_unknown=raw=="true",
            Some("invalid")=>state.invalid=raw=="true",
            Some("failure")=>state.failed=Some(serde_json::from_str(raw).map_err(|_|STORAGE)?),
            Some("delivery")=>{
                let(id,body):(Uuid,Value)=serde_json::from_str(raw).map_err(|_|STORAGE)?;
                state.last=Some(reply::parse(&body.to_string(),&[])?);
                state.last_id=Some(id);
            }
            _=>return Err(STORAGE.into()),
        }
    }
    if let Some(id) = state.last_id
        && state.has_questions()
    {
        let replies = db.query(
            "SELECT text FROM entry WHERE conversation=? AND purpose='answer' AND target=?",
            &[json!(conversation), json!(id)],
        )?;
        if let [r] = replies.as_slice() {
            state.answers =
                serde_json::from_str(r[0].as_str().ok_or(STORAGE)?).map_err(|_| STORAGE)?;
        }
    }
    Ok(state)
}
