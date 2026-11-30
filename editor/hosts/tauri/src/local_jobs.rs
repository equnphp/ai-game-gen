// Save与Artifact共用一个设备journal actor；所有跨锁操作先释放journal，再调用Host。
use crate::{artifact_store::{ArtifactStore,now_ms},core::{Host,NativeProjectContext},compiler_component::CompilerComponents,sqlite::{Sqlite,SqliteApi},wire::*};
use serde_json::{json,Value};
use std::{collections::VecDeque,path::PathBuf,sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},panic::{catch_unwind,AssertUnwindSafe}};
type Work=Box<dyn FnOnce()+Send+'static>;
#[derive(Default)]struct Lane {queue:VecDeque<Work>,running:usize}
pub(crate) struct Journal {pub store:ArtifactStore,pub store_id:String,_artifacts:std::fs::File}
pub(crate) struct LocalJobs {
    pub host:Arc<Mutex<Host>>,pub components:Arc<CompilerComponents>,pub instance_id:String,
    directory:PathBuf,ready:AtomicBool,identity:Mutex<Option<String>>,journal:Mutex<Option<Journal>>,save_lane:Mutex<Lane>,artifact_lane:Mutex<Lane>,
}
impl LocalJobs {
    pub fn new(host:Arc<Mutex<Host>>,components:Arc<CompilerComponents>,directory:PathBuf)->Arc<Self>{Arc::new(Self{host,components,instance_id:id(),directory,ready:AtomicBool::new(false),identity:Mutex::new(None),journal:Mutex::new(None),save_lane:Mutex::new(Lane::default()),artifact_lane:Mutex::new(Lane::default())})}
    pub fn start(self:&Arc<Self>){let service=self.clone();let _=std::thread::Builder::new().name("gamegen-journal-open".into()).spawn(move||{if let Err(f)=service.ensure(){eprintln!("local journal unavailable: {}",f.code);}});}
    pub fn require_ready(&self)->Result<()>{need(self.ready.load(Ordering::Acquire),"JOURNAL_UNAVAILABLE")}
    fn ensure(&self)->Result<()> {
        if self.ready.load(Ordering::Acquire){return Ok(());}
        let provider=self.host.lock().map_err(|_|Fault::new("INTERNAL_ERROR"))?.native_api()?;
        let mut actor=self.journal.lock().map_err(|_|Fault::new("JOURNAL_UNAVAILABLE"))?;
        if actor.is_none(){
            let api=SqliteApi::from_provider(provider)?;let store=ArtifactStore::open(api,self.directory.clone())?;
            let rows=store.db.query("SELECT store_id FROM service_meta WHERE singleton=1",&[])?;
            let store_id=rows.first().and_then(|r|r.first()).and_then(Value::as_str).filter(|s|uuid(s)).ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))?.to_owned();
            if store.writable{
                store.write(|db|{
                    // 旧进程的句柄与消费者活性都不能从旧成功回执推断；输出终态仍原样保留。
                    db.run("UPDATE source_bindings SET state='awaiting_project_reopen' WHERE state='active'",&[])?;
                    db.run("UPDATE snapshot_owners SET state='unknown',bridge_closed=1 WHERE state<>'released'",&[])?;
                    db.run("UPDATE plans SET state='expired' WHERE state IN('preparing','prepared')",&[])?;
                    db.run("UPDATE jobs SET state='NEEDS_USER',phase='recovery',recovery='awaiting_project',updated_at_ms=? WHERE state IN('PREPARED','QUEUED','RUNNING','COMMITTING')",&[json!(now_ms())])?;
                    db.run("UPDATE requests SET status='unknown',updated_at_ms=? WHERE status='pending'",&[json!(now_ms())])?;
                    if store.save_extension{
                        db.run("UPDATE save_requests SET status='unknown',updated_at_ms=? WHERE status='pending'",&[json!(now_ms())])?;
                        db.run("UPDATE save_core_operations SET state='unknown',updated_at_ms=? WHERE state IN('prepared','submitted')",&[json!(now_ms())])?;
                        db.run("UPDATE save_capture_intents SET state='needs_project',recovery=CASE WHEN snapshot_json IS NULL THEN 'reconcile_capture' ELSE 'refresh_owner' END,updated_at_ms=? WHERE state NOT IN('handed_off','cancelled','failed')",&[json!(now_ms())])?;
                        db.run("UPDATE save_capture_intents SET recovery='reconcile_release',updated_at_ms=? WHERE state='handed_off' AND EXISTS(SELECT 1 FROM save_owner_links l JOIN snapshot_owners o USING(owner_id) WHERE l.handoff_id=save_capture_intents.handoff_id AND o.state<>'released')",&[json!(now_ms())])?;
                    }Ok(())
                })?;
            }
            *self.identity.lock().map_err(|_|Fault::new("JOURNAL_UNAVAILABLE"))?=Some(store_id.clone());
            let artifacts=self.directory.join("artifacts");std::fs::create_dir_all(&artifacts).map_err(|_|Fault::new("JOURNAL_UNAVAILABLE"))?;let artifacts_lease=crate::store_io::directory_lease(&artifacts)?;
            eprintln!("local journal opened; writable={}, save_extensions={}",store.writable,store.save_extension&&store.legacy_extension);
            *actor=Some(Journal{store,store_id,_artifacts:artifacts_lease});
        }
        self.ready.store(true,Ordering::Release);Ok(())
    }
    // 超时响应只读此短锁缓存，不能再等住正在执行磁盘I/O的journal。
    pub fn artifact_root(&self)->PathBuf{self.directory.join("artifacts")}
    pub fn store_identity(&self)->Option<String>{self.identity.lock().ok().and_then(|s|s.clone())}
    pub fn access<T>(&self,body:impl FnOnce(&mut Journal)->Result<T>)->Result<T>{
        let mut actor=self.journal.lock().map_err(|_|Fault::new("JOURNAL_UNAVAILABLE"))?;
        body(actor.as_mut().ok_or_else(||Fault::new("JOURNAL_UNAVAILABLE"))?)
    }
    pub fn enqueue(self:&Arc<Self>,artifact:bool,cleanup:bool,work:Work)->Result<()> {
        let lane=if artifact{&self.artifact_lane}else{&self.save_lane};let mut queue=lane.lock().map_err(|_|Fault::new("INTERNAL_ERROR"))?;
        // 清理保留独立的必要排队空间；新capture不能把取消/恢复全部挡住。
        need(queue.queue.len()<if cleanup{32}else{16},"QUEUE_FULL")?;
        let maximum=if artifact{2}else{1};
        if queue.running<maximum{
            queue.running+=1;let service=self.clone();
            // 创建失败时尚未入队，不留下将来突然执行的“失败”命令。
            if std::thread::Builder::new().name(if artifact{"gamegen-artifact"}else{"gamegen-save"}.into()).spawn(move||service.worker(artifact)).is_err(){queue.running-=1;return Err(Fault::new("INTERNAL_ERROR"));}
        }
        if cleanup{queue.queue.push_front(work);}else{queue.queue.push_back(work);}Ok(())
    }
    fn worker(self:Arc<Self>,artifact:bool){
        let lane=if artifact{&self.artifact_lane}else{&self.save_lane};
        loop{let work={let mut queue=lane.lock().unwrap_or_else(|p|p.into_inner());match queue.queue.pop_front(){Some(w)=>w,None=>{queue.running-=1;return;}}};
            // 每项工作自行记真实失败；意外panic保留耐久pending，不能伪造成功或清掉原ID。
            if catch_unwind(AssertUnwindSafe(work)).is_err(){eprintln!("local job worker stopped one operation; durable request requires reconciliation");}
        }
    }
}
pub(crate) fn bind_source(db:&Sqlite,context:&NativeProjectContext)->Result<()> {
    let directory=context.directory.file_name().and_then(|s|s.to_str()).filter(|s|crate::workspace::directory_name(s)).ok_or_else(||Fault::new("SESSION_CHANGED"))?;
    let expected=vec![json!(crate::workspace::PRINCIPAL_ID),json!(crate::workspace::WORKSPACE_ID),json!(context.project_id),json!(context.branch_id),json!(directory),json!(context.host_id),json!(context.session_id),json!(context.core_id),json!(context.protocol)];
    let old=db.query("SELECT principal_scope_id,workspace_id,project_id,branch_id,directory_name,host_instance_id,session_id,core_instance_id,core_protocol FROM source_bindings WHERE binding_id=?",&[json!(context.binding_id)])?;
    if let Some(row)=old.first(){need(*row==expected,"SESSION_CHANGED")?;return Ok(());}
    db.run("INSERT INTO source_bindings VALUES(?,?,?,?,?,?,?,?,?,?,'active',?)",&[json!(context.binding_id),expected[0].clone(),expected[1].clone(),expected[2].clone(),expected[3].clone(),expected[4].clone(),expected[5].clone(),expected[6].clone(),expected[7].clone(),expected[8].clone(),json!(now_ms())])
}
