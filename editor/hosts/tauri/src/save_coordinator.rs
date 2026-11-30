// Save端口的准入队列只做短事务；Core工作另行排队，lookup与取消不会等着证据查询。
use crate::{contracts::{rpc,RpcContract},local_jobs::LocalJobs,core::NativeProjectContext,save_store as store,wire::*};
use serde_json::{json,Value};
use std::{collections::{HashMap,VecDeque},sync::{Arc,Mutex,Condvar,atomic::{AtomicBool,AtomicUsize,Ordering}},time::{Instant,Duration}};
const METHODS:[&str;7]=["save.describe","save.capture","save.handoff.read","save.handoff.list","save.request.lookup","save.handoff.cancel","save.handoff.recover"];
pub(crate) struct Call {result:Mutex<Option<Value>>,ready:Condvar,handoff:Mutex<Value>}
impl Call {
    pub fn new()->Arc<Self>{Arc::new(Self{result:Mutex::new(None),ready:Condvar::new(),handoff:Mutex::new(Value::Null)})}
    pub fn finish(&self,value:Value){if let Ok(mut result)=self.result.lock(){if result.is_none(){*result=Some(value);self.ready.notify_all();}}}
    pub fn wait(&self,deadline:Instant)->Option<Value>{let mut result=self.result.lock().ok()?;loop{if let Some(value)=result.as_ref(){return Some(value.clone());}let left=deadline.checked_duration_since(Instant::now())?;let(next,_)=self.ready.wait_timeout(result,left).ok()?;result=next;}}
    pub fn bind(&self,id:&str){if let Ok(mut value)=self.handoff.lock(){*value=json!(id);}}
    pub fn handoff(&self)->Value{self.handoff.lock().map(|id|id.clone()).unwrap_or(Value::Null)}
}
struct Reservation {hash:String,call:Arc<Call>}
type Admission=Box<dyn FnOnce()+Send+'static>;
#[derive(Default)]struct Queue {items:VecDeque<Admission>,running:bool,reservations:HashMap<String,Reservation>}
pub(crate) struct Active {pub cancel:Arc<AtomicBool>,pub users:usize}
pub(crate) struct SaveCoordinator {pub jobs:Arc<LocalJobs>,admission:Mutex<Queue>,pub active:Mutex<HashMap<String,Active>>,pending:AtomicUsize,captures:AtomicUsize}
struct Pending<'a>{service:&'a SaveCoordinator,capture:bool}
impl Drop for Pending<'_>{fn drop(&mut self){self.service.pending.fetch_sub(1,Ordering::AcqRel);if self.capture{self.service.captures.fetch_sub(1,Ordering::AcqRel);}}}
impl SaveCoordinator {
    pub fn new(jobs:Arc<LocalJobs>)->Arc<Self>{Arc::new(Self{jobs,admission:Mutex::new(Queue::default()),active:Mutex::new(HashMap::new()),pending:AtomicUsize::new(0),captures:AtomicUsize::new(0)})}
    fn pending(&self,capture:bool)->Result<Pending<'_>>{
        // 总计16个等待者，其中至少4个位置不被新capture占用；与Host端口计数彼此独立。
        if capture&&self.captures.fetch_add(1,Ordering::AcqRel)>=12{self.captures.fetch_sub(1,Ordering::AcqRel);return Err(Fault::new("QUEUE_FULL"));}
        if self.pending.fetch_add(1,Ordering::AcqRel)>=16{self.pending.fetch_sub(1,Ordering::AcqRel);if capture{self.captures.fetch_sub(1,Ordering::AcqRel);}return Err(Fault::new("QUEUE_FULL"));}
        Ok(Pending{service:self,capture})
    }
    pub fn invoke(self:&Arc<Self>,request:Value,started:Instant)->Value{
        let deadline=started+Duration::from_secs(15);let method=request["method"].as_str().unwrap_or("");
        let validate:Result<()>=(||{let bytes=serde_json::to_vec(&request).map_err(|_|Fault::new("INVALID_MESSAGE"))?;parse(&bytes,262144)?;
            need(request["protocolVersion"]=="1.0","UNSUPPORTED_PROTOCOL")?;need(METHODS.contains(&method),"UNSUPPORTED_METHOD")?;
            rpc(RpcContract::Save,method,false,&request).map_err(|_|Fault::new("INVALID_MESSAGE"))?;
            if method=="save.capture"{need(u64_string(&request["params"]["expectedRevision"])?<=i64::MAX as u64,"INVALID_MESSAGE")?;}Ok(())})();
        if let Err(f)=validate{return self.error(&request,&f.code,"not_submitted",Value::Null);}
        let _pending=match self.pending(method=="save.capture"){Ok(p)=>p,Err(f)=>return self.error(&request,&f.code,"not_submitted",Value::Null)};
        let command=["save.capture","save.handoff.cancel","save.handoff.recover"].contains(&method);let hash=match store::request_hash(&request){Ok(h)=>h,Err(_)=>return self.error(&request,"INVALID_MESSAGE","not_submitted",Value::Null)};
        if Instant::now()>=deadline{return self.error(&request,"TIMEOUT","not_submitted",Value::Null);}
        // 只观察真实native代次，不持SourceLease；排队期间换源后只能拒绝，不能借后来新源。
        // 旧耐久结果仍在actor中优先返回，因此明确的不可用观察也不会使旧成功依赖当前会话。
        let observed=if method=="save.capture"{Some(match self.jobs.host.try_lock(){
            Ok(host)=>host.source_context(request["params"]["projectId"].as_str().unwrap(),request["params"]["branchId"].as_str().unwrap()),
            Err(std::sync::TryLockError::WouldBlock)=>Err(Fault::new("QUEUE_FULL")),Err(_)=>Err(Fault::new("INTERNAL_ERROR")),
        })}else{None};
        let call=Call::new();let key=request["requestId"].as_str().unwrap().to_owned();
        let registered=(||->Result<Arc<Call>>{
            let mut queue=self.admission.lock().map_err(|_|Fault::new("JOURNAL_UNAVAILABLE"))?;
            if command{if let Some(old)=queue.reservations.get(&key){need(old.hash==hash,"IDEMPOTENCY_CONFLICT")?;return Ok(old.call.clone());}}
            need(queue.items.len()<if method=="save.capture"{64}else{128},"QUEUE_FULL")?;
            if !queue.running{queue.running=true;let service=self.clone();if std::thread::Builder::new().name("gamegen-save-admission".into()).spawn(move||service.drain()).is_err(){queue.running=false;return Err(Fault::new("INTERNAL_ERROR"));}}
            if command{queue.reservations.insert(key.clone(),Reservation{hash,call:call.clone()});}
            let(service,r,c)=(self.clone(),request.clone(),call.clone());queue.items.push_back(Box::new(move||{
                // panic后的原ID仍可查询；不能把潜在已提交的事务改报未受理。
                let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||service.admit(&r,&c,observed)));
                let failed=match result{Ok(Ok(()))=>None,Ok(Err(f))=>Some(service.error(&r,&f.code,if f.outcome=="submitted_unknown"||!c.handoff().is_null(){"submitted_unknown"}else{"not_submitted"},c.handoff())),Err(_)=>Some(service.error(&r,"INTERNAL_ERROR","submitted_unknown",c.handoff()))};if let Some(response)=failed{c.finish(response.clone());service.finish(&r,response);}
            }));Ok(call.clone())
        })();
        let call=match registered{Ok(c)=>c,Err(f)=>return self.error(&request,&f.code,"not_submitted",Value::Null)};
        let response=call.wait(deadline).unwrap_or_else(||self.error(&request,"TIMEOUT","submitted_unknown",call.handoff()));
        if rpc(RpcContract::Save,method,true,&response).is_err(){return self.error(&request,"INTERNAL_ERROR","submitted_unknown",call.handoff());}response
    }
    fn drain(self:Arc<Self>){loop{let item={let mut q=self.admission.lock().unwrap_or_else(|p|p.into_inner());match q.items.pop_front(){Some(i)=>i,None=>{q.running=false;return;}}};item();}}
    pub fn error(&self,request:&Value,code:&str,outcome:&str,handoff:Value)->Value{
        let allowed=["INVALID_MESSAGE","UNSUPPORTED_PROTOCOL","UNSUPPORTED_METHOD","STORE_CHANGED","SESSION_REQUIRED","SESSION_CHANGED","CORE_PROTOCOL_UNSUPPORTED","REVISION_CONFLICT","DRAFT_EVIDENCE_INVALID","IDEMPOTENCY_CONFLICT","HANDOFF_CONFLICT","NOT_FOUND","TOO_LATE","NEEDS_PROJECT","LEGACY_CONTEXT_MISSING","QUEUE_FULL","LIMIT_EXCEEDED","JOURNAL_UNAVAILABLE","TIMEOUT","CORE_FAILURE","INTERNAL_ERROR"];
        let code=if allowed.contains(&code){code}else if code.starts_with("JOB_STORE")||code.starts_with("SQLITE_"){"JOURNAL_UNAVAILABLE"}else{"INTERNAL_ERROR"};
        let store=self.jobs.store_identity().map(Value::String).unwrap_or(Value::Null);store::failure(request,code,outcome,handoff,store,Value::Null)
    }
    pub fn finish(&self,request:&Value,response:Value){
        // 只读请求可使用自己的ID；绝不能凭同ID终结另一个command reservation。
        if !["save.capture","save.handoff.cancel","save.handoff.recover"].contains(&request["method"].as_str().unwrap_or("")){return;}
        let Ok(hash)=store::request_hash(request)else{return;};
        // 旧worker清理晚到时也只能交付冻结原回执，不能覆盖后续原ID查询得到的事实。
        let authoritative=match self.jobs.access(|j|store::existing(&j.store.db,request)){Ok(Some(original))=>original,Ok(None)=>response,Err(_)=>self.error(request,"JOURNAL_UNAVAILABLE","submitted_unknown",response["error"]["handoffId"].clone())};
        if let Ok(mut q)=self.admission.lock(){let key=request["requestId"].as_str().unwrap_or("");
            if q.reservations.get(key).is_some_and(|res|res.hash==hash){if let Some(res)=q.reservations.remove(key){res.call.finish(authoritative);}}
        }
    }
    pub fn enqueue_external(self:&Arc<Self>,work:Admission)->Result<()>{
        let mut queue=self.admission.lock().map_err(|_|Fault::new("JOURNAL_UNAVAILABLE"))?;need(queue.items.len()<128,"QUEUE_FULL")?;
        if !queue.running{queue.running=true;let service=self.clone();if std::thread::Builder::new().name("gamegen-save-admission".into()).spawn(move||service.drain()).is_err(){queue.running=false;return Err(Fault::new("INTERNAL_ERROR"));}}
        queue.items.push_back(work);Ok(())
    }

    fn immediate(&self,request:&Value,call:&Call,result:Value){call.finish(result.clone());self.finish(request,result);}
    fn admit(self:&Arc<Self>,request:&Value,call:&Arc<Call>,observed:Option<Result<NativeProjectContext>>)->Result<()>{
        self.jobs.require_ready()?;let method=string(request,"method")?;
        self.jobs.access(|j|{if method!="save.describe"{need(request["params"]["expectedStoreId"]==j.store_id,"STORE_CHANGED")?;}need(j.store.save_extension&&j.store.legacy_extension,"JOURNAL_UNAVAILABLE")?;if !["save.describe","save.handoff.read","save.handoff.list"].contains(&method){need(j.store.writable,"JOURNAL_UNAVAILABLE")?;}Ok(())})?;
        if method=="save.describe"{let store_id=self.jobs.access(|j|Ok(j.store_id.clone()))?;self.immediate(request,call,store::reply(request,json!({"storeId":store_id,"serviceInstanceId":self.jobs.instance_id,"coreProtocolRequired":"1.1","methods":METHODS,"limits":{"maxLivePerBinding":16,"maxLivePerPrincipal":64,"maxPendingCalls":16,"commandWaitMs":15000,"maxCaptureRecords":10000}})));return Ok(());}
        if ["save.handoff.read","save.handoff.list","save.request.lookup"].contains(&method){
            let data=self.jobs.access(|j|j.store.db.read_snapshot(|db|match method{"save.handoff.read"=>store::handoff(db,string(&request["params"],"handoffId")?),"save.handoff.list"=>store::list(db,&request["params"]),_=>store::lookup(db,&request["params"]["targetRequestId"])}));
            match data{Ok(data)=>self.immediate(request,call,store::reply(request,data)),Err(f)=>self.immediate(request,call,self.error(request,&f.code,"not_submitted",Value::Null))}return Ok(());
        }
        let prior=self.jobs.access(|j|{let lookup=store::lookup(&j.store.db,&request["requestId"])?;if lookup["found"]==true{let original=store::existing(&j.store.db,request)?;Ok(Some(original.unwrap_or_else(||store::failure(request,"TIMEOUT","submitted_unknown",lookup["handoffId"].clone(),json!(j.store_id),Value::Null))))}else{Ok(None)}})?;
        if let Some(response)=prior{self.immediate(request,call,response);return Ok(());}
        match method{"save.capture"=>self.admit_capture(request,call,observed.ok_or_else(||Fault::new("INTERNAL_ERROR"))??),_=>self.admit_control(request,call)}
    }
    fn admit_capture(self:&Arc<Self>,request:&Value,call:&Arc<Call>,observed:NativeProjectContext)->Result<()>{crate::save_worker::admit_capture(self,request,call,observed)}
    fn admit_control(self:&Arc<Self>,request:&Value,call:&Arc<Call>)->Result<()>{crate::save_worker::admit_control(self,request,call)}
}
