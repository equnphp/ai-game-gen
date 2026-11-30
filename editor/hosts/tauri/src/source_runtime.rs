// 后台协调器复用Host的任务与单结果槽；取消仅置位，避免关闭回调反向获取Host锁。
use crate::{core::{Host,NativeProjectContext},source_lease::SourceLease,wire::*};
use serde_json::{json,Value};
use std::{sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},time::Duration};
pub(crate) struct SourceRuntime {pub context:NativeProjectContext,host:Arc<Mutex<Host>>,cancel:Arc<AtomicBool>,_lease:SourceLease}
impl SourceRuntime {
    pub fn acquire(host:Arc<Mutex<Host>>,project:&str,branch:&str,cancel:Arc<AtomicBool>)->Result<Self>{
        Self::acquire_with_cancel(host,project,branch,cancel,None)
    }
    pub fn acquire_with_cancel(host:Arc<Mutex<Host>>,project:&str,branch:&str,cancel:Arc<AtomicBool>,extra:Option<Arc<dyn Fn()+Send+Sync>>)->Result<Self>{
        // extra只允许gga_cancel等无需Host的跨线程取消入口；不能在此回调中反向锁Host。
        let flag=cancel.clone();let (context,lease)=host.lock().map_err(|_|Fault::new("INTERNAL_ERROR"))?.acquire_source(project,branch,Arc::new(move||{flag.store(true,Ordering::Release);if let Some(cancel)=&extra{cancel();}}))?;
        Ok(Self{context,host,cancel,_lease:lease})
    }
    pub fn cancelled(&self)->bool{self.cancel.load(Ordering::Acquire)}
    pub fn request(&self,operation:&str,request_id:&str,params:Value,revision:Option<&str>)->Value{
        let mut request=json!({"protocolVersion":self.context.protocol,"requestId":request_id,"projectId":self.context.project_id,"op":operation,"params":params});
        if let Some(revision)=revision{request["expectedRevision"]=json!(revision);}request
    }
    pub fn call(&self,request:&Value,cancellable:bool)->Result<Value>{
        let bytes=serde_json::to_vec(request).map_err(|_|Fault::new("INVALID_MESSAGE"))?;self.call_bytes(&bytes,cancellable)
    }
    pub fn call_bytes(&self,bytes:&[u8],cancellable:bool)->Result<Value>{
        let request=parse(bytes,2097152)?;let request_id=string(&request,"requestId")?;
        let reference={let mut host=self.host.lock().map_err(|_|Fault::new("INTERNAL_ERROR"))?;
            if let Some(existing)=host.source_existing_task(&self.context.binding_id,request_id)?{existing}
            else{
                if cancellable&&request["op"]=="snapshot.capture"{
                    // 与关闭回调共用Host锁：关闭已经开始就绝不迟到提交新的capture。
                    need(!self.cancelled(),"CANCELLED_BEFORE_SUBMIT")?;
                    let current=host.source_context(&self.context.project_id,&self.context.branch_id)?;
                    need(current.binding_id==self.context.binding_id&&!self.cancelled(),"CANCELLED_BEFORE_SUBMIT")?;
                }
                string(&host.source_submit_raw(&self.context.binding_id,bytes)?,"taskRef")?.to_owned()
            }
        };let mut cancellation_sent=false;
        loop{
            if cancellable&&self.cancelled()&&!cancellation_sent{
                // TOO_LATE只代表不能取消；仍须接收原任务终态并对账已提交的consumer。
                let result=self.host.lock().map_err(|_|unknown())?.source_task(&self.context.binding_id,"task.cancel",&reference);
                if result.is_ok()||result.as_ref().is_err_and(|f|["BUSY","CORE_ABI"].contains(&f.code.as_str())){cancellation_sent=true;}
            }
            let status=self.host.lock().map_err(|_|unknown())?.source_task(&self.context.binding_id,"task.status",&reference).map_err(|_|unknown())?;
            let terminal=["SUCCEEDED","FAILED","CANCELLED"].contains(&status["state"].as_str().unwrap_or(""));
            if terminal{
                let result=self.host.lock().map_err(|_|unknown())?.source_task(&self.context.binding_id,"task.result",&reference);
                match result{
                    Ok(result)=>{
                        let bytes=unblob(&result["coreResultUtf8"],8388608).map_err(|_|unknown())?;
                        let value=parse(&bytes,8388608).map_err(|_|unknown())?;
                        need(result["binary"].is_null()&&value["requestId"]==request["requestId"]&&value["op"]==request["op"]&&value["ok"].is_boolean(),"CORE_CONTRACT_VIOLATION").map_err(|_|unknown())?;
                        // 已知回执优先：释放槽失败不能把一次已知成功改报重新提交。
                        if let Ok(mut host)=self.host.lock(){let _=host.source_task(&self.context.binding_id,"task.release",&reference);}
                        return Ok(value);
                    },
                    Err(f)if ["BUSY","NOT_READY"].contains(&f.code.as_str())=>{},
                    Err(_)=>return Err(unknown()),
                }
            }
            // RPC的15秒期限在外层等待器；worker不因期限重发原Core副作用。
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    pub fn has_owned(&self,original:&str)->Result<bool>{Ok(self.host.lock().map_err(|_|unknown())?.source_existing_task(&self.context.binding_id,original)?.is_some())}
    pub fn pending(&self,original:&str)->Result<bool>{self.host.lock().map_err(|_|unknown())?.source_request_pending(&self.context.binding_id,original)}
    pub fn current(&self)->Result<()> {let context=self.host.lock().map_err(|_|unknown())?.source_context(&self.context.project_id,&self.context.branch_id)?;need(context.binding_id==self.context.binding_id,"SESSION_CHANGED")}
    pub fn lookup(&self,original:&str)->Result<Option<Value>>{Ok(self.lookup_observed(original)?.2)}
    pub fn lookup_observed(&self,original:&str)->Result<(String,Value,Option<Value>)>{
        let query_id=id();let request=self.request("request.lookup",&query_id,json!({"targetRequestId":original}),None);
        let receipt=self.call(&request,false)?;need(receipt["ok"]==true,"CORE_LOOKUP_FAILED")?;
        if receipt["data"]["status"]=="not_found"{return Ok((query_id,receipt,None));}
        need(receipt["data"]["status"]=="SUCCEEDED"&&receipt["data"]["error"].is_null()&&receipt["data"]["result"]["requestId"]==original&&receipt["data"]["op"].is_string()&&receipt["data"]["op"]==receipt["data"]["result"]["op"],"CORE_CONTRACT_VIOLATION")?;
        let result=receipt["data"]["result"].clone();Ok((query_id,receipt,Some(result)))
    }

}
fn unknown()->Fault{let mut fault=Fault::new("RESULT_UNKNOWN");fault.outcome="submitted_unknown";fault}
pub(crate) fn snapshot_from(receipt:&Value,context:&NativeProjectContext)->Result<(Value,String)>{
    need(receipt["ok"]==true&&["snapshot.capture","snapshot.retain"].contains(&receipt["op"].as_str().unwrap_or("")),"CORE_CONTRACT_VIOLATION")?;
    let data=&receipt["data"];need(data["projectId"]==context.project_id&&data["branchId"]==context.branch_id&&data["manifestFormat"]==2,"SNAPSHOT_MISMATCH")?;
    let consumer=string(data,"consumerId")?;need(uuid(consumer),"CORE_CONTRACT_VIOLATION")?;
    let snapshot=json!({"projectId":data["projectId"],"branchId":data["branchId"],"snapshotId":data["snapshotId"],"headRevision":data["headRevision"],"manifestHash":data["manifestHash"],"schemaCatalogHash":data["schemaCatalogHash"]});
    need(snapshot["snapshotId"].as_str().is_some_and(uuid),"CORE_CONTRACT_VIOLATION")?;u64_string(&snapshot["headRevision"])?;
    for key in ["manifestHash","schemaCatalogHash"]{let s=string(&snapshot,key)?;need(s.len()==71&&s.starts_with("sha256:")&&s[7..].bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)),"CORE_CONTRACT_VIOLATION")?;}
    Ok((snapshot,consumer.into()))
}

// 冻结Core回执没有commitUnknown字段；这些错误不能用FAILED字样证明消费者没有创建。
pub(crate) fn effect_unknown(receipt:&Value)->bool{
    receipt["ok"]==false&&["IO_ERROR","STORAGE_FULL","DATABASE_CORRUPT","INTERNAL_ERROR","LIMIT_EXCEEDED","OUT_OF_MEMORY"].contains(&receipt["error"]["code"].as_str().unwrap_or(""))
}
