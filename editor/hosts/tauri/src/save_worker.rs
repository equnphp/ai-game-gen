// 原Core字节先入耐久journal，worker只在本次证据全部通过后提交；失败不自动改用户选择。
use crate::{core::NativeProjectContext,local_jobs::bind_source,save_coordinator::{SaveCoordinator,Call,Active},save_store as store,source_runtime::{SourceRuntime,snapshot_from},sqlite::Sqlite,wire::*};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{sync::{Arc,atomic::{AtomicBool,Ordering}},time::Duration};
fn unknown(mut fault:Fault)->Fault{fault.outcome="submitted_unknown";fault}
fn write<T>(service:&SaveCoordinator,body:impl FnOnce(&Sqlite)->Result<T>)->Result<T>{service.jobs.access(|j|j.store.write(body)).map_err(unknown)}
fn text(value:&Value)->Result<&str>{value.as_str().ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))}
fn complete(db:&Sqlite,request:&Value,response:&Value)->Result<()> {
    crate::contracts::rpc(crate::contracts::RpcContract::Save,text(&request["method"])?,true,response)?;
    need(response["requestId"]==request["requestId"],"JOB_STORE_CORRUPT")?;
    let prior=db.query("SELECT status,response_json FROM save_requests WHERE principal_scope_id=? AND request_id=?",&[json!(store::PRINCIPAL),request["requestId"].clone()])?;need(prior.len()==1,"JOB_STORE_CORRUPT")?;
    if ["succeeded","failed"].contains(&prior[0][0].as_str().unwrap_or("")){need(store::existing(db,request)?.is_some(),"JOB_STORE_CORRUPT")?;return Ok(());}
    db.run("UPDATE save_requests SET status=?,response_json=?,updated_at_ms=? WHERE principal_scope_id=? AND request_id=?",&[json!(if response["ok"]==true{"succeeded"}else{"failed"}),json!(store::encoded(response)?),json!(crate::artifact_store::now_ms()),json!(store::PRINCIPAL),request["requestId"].clone()])
}
fn core_record(db:&Sqlite,handoff:&str,owner:&str,binding:&str,request:&Value,raw:&[u8])->Result<()> {
    let now=crate::artifact_store::now_ms();
    db.run_blob("INSERT INTO save_core_operations(core_request_id,handoff_id,owner_id,binding_id,operation,request_utf8,request_sha256,state,result_json,created_at_ms,updated_at_ms) VALUES(?,?,?,?,?,?,?,'prepared',NULL,?,?)",&[request["requestId"].clone(),json!(handoff),json!(owner),json!(binding),request["op"].clone(),Value::Null,json!(format!("sha256:{:x}",Sha256::digest(raw))),json!(now),json!(now)],6,raw)
}
fn command_record(db:&Sqlite,request:&Value,handoff:&str)->Result<()> {
    let now=crate::artifact_store::now_ms();db.run("INSERT INTO save_requests VALUES(?,?,?,?,?,?,'pending',NULL,?,?)",&[json!(store::PRINCIPAL),request["requestId"].clone(),request["method"].clone(),json!(store::request_hash(request)?),json!(handoff),json!(store::encoded(request)?),json!(now),json!(now)])
}
fn validate_context(context:&NativeProjectContext)->Result<()>{need(context.protocol=="1.1","CORE_PROTOCOL_UNSUPPORTED")?;need(context.format==2&&context.writable,"SESSION_CHANGED")}
fn matching_origin(db:&Sqlite,handoff:&str,context:&NativeProjectContext)->Result<()> {
    let rows=db.query("SELECT b.workspace_id,b.directory_name,i.project_id,i.branch_id FROM save_capture_intents i JOIN source_bindings b ON b.binding_id=i.binding_id WHERE i.handoff_id=? AND i.principal_scope_id=?",&[json!(handoff),json!(store::PRINCIPAL)])?;
    let expected=vec![json!(crate::workspace::WORKSPACE_ID),json!(context.directory.file_name().and_then(|s|s.to_str()).ok_or_else(||Fault::new("SESSION_CHANGED"))?),json!(context.project_id),json!(context.branch_id)];
    need(rows.len()==1&&rows[0]==expected,"NEEDS_PROJECT")
}
pub(crate) fn admit_capture(service:&Arc<SaveCoordinator>,request:&Value,call:&Arc<Call>,observed:NativeProjectContext)->Result<()> {
    validate_context(&observed)?;
    let params=&request["params"];let cancel=Arc::new(AtomicBool::new(false));
    let source=SourceRuntime::acquire(service.jobs.host.clone(),string(params,"projectId")?,string(params,"branchId")?,cancel.clone())?;validate_context(&source.context)?;
    need(source.context.binding_id==observed.binding_id&&source.context.host_id==observed.host_id&&source.context.session_id==observed.session_id&&source.context.core_id==observed.core_id&&source.context.directory==observed.directory&&source.context.project_id==observed.project_id&&source.context.branch_id==observed.branch_id&&source.context.protocol==observed.protocol,"SESSION_CHANGED")?;
    let(handoff,owner,core_id)=(id(),id(),id());let core_request=source.request("snapshot.capture",&core_id,json!({"purpose":params["purpose"],"label":params["label"]}),params["expectedRevision"].as_str());
    let raw=serde_json::to_vec(&core_request).map_err(|_|Fault::new("INTERNAL_ERROR"))?;
    source.current()?;
    write(service,|db|{
        need(store::one(db,"SELECT COUNT(*) FROM save_capture_intents WHERE origin_kind='rpc1'",&[])?.as_u64().is_some_and(|n|n<10000),"LIMIT_EXCEEDED")?;
        let live="state NOT IN('cancelled','failed','handed_off')";
        need(store::one(db,&format!("SELECT COUNT(*) FROM save_capture_intents WHERE principal_scope_id=? AND {live}"),&[json!(store::PRINCIPAL)])?.as_u64().is_some_and(|n|n<64),"LIMIT_EXCEEDED")?;
        need(store::one(db,&format!("SELECT COUNT(*) FROM save_capture_intents WHERE binding_id=? AND {live}"),&[json!(source.context.binding_id)])?.as_u64().is_some_and(|n|n<16),"LIMIT_EXCEEDED")?;
        bind_source(db,&source.context)?;let ordinal=store::one(db,"SELECT next_handoff_ordinal FROM save_service_meta WHERE singleton=1",&[])?.as_i64().filter(|n|*n<i64::MAX).ok_or_else(||Fault::new("LIMIT_EXCEEDED"))?+1;
        db.run("UPDATE save_service_meta SET next_handoff_ordinal=? WHERE singleton=1",&[json!(ordinal)])?;let now=crate::artifact_store::now_ms();
        db.run("INSERT INTO save_capture_intents(handoff_id,principal_scope_id,origin_kind,origin_request_id,request_hash,binding_id,planned_owner_id,project_id,branch_id,expected_revision_text,purpose,label,draft_choice_json,state,snapshot_json,current_owner_id,cancel_requested,artifact_request_id,artifact_job_id,recovery,last_error_json,handoff_ordinal,created_at_ms,updated_at_ms) VALUES(?,?,'rpc1',?,?,?,?,?,?,?,?,?,?,'capturing',NULL,NULL,0,NULL,NULL,'none',NULL,?,?,?)",&[json!(handoff),json!(store::PRINCIPAL),request["requestId"].clone(),json!(store::request_hash(request)?),json!(source.context.binding_id),json!(owner),params["projectId"].clone(),params["branchId"].clone(),params["expectedRevision"].clone(),params["purpose"].clone(),params["label"].clone(),json!(store::encoded(&params["draftChoice"])?),json!(ordinal),json!(now),json!(now)])?;
        command_record(db,request,&handoff)?;core_record(db,&handoff,&owner,&source.context.binding_id,&core_request,&raw)
    })?;
    call.bind(&handoff);service.active.lock().map_err(|_|unknown(Fault::new("INTERNAL_ERROR")))?.insert(handoff.clone(),Active{cancel,users:1});
    let(s,r,h)=(service.clone(),request.clone(),handoff.clone());
    if let Err(f)=service.jobs.enqueue(false,false,Box::new(move||run_capture(&s,&r,&h,source,&raw,false))){service.active.lock().ok().map(|mut a|a.remove(&handoff));mark_unknown(service,&handoff,"reconcile_capture");return Err(unknown(f));}Ok(())
}
fn evidence(source:&SourceRuntime,request:&Value)->Result<bool>{
    let choice=&request["params"]["draftChoice"];if choice["mode"]=="saved_only"{return Ok(true);}
    let revision=u64_string(&request["params"]["expectedRevision"])?;
    for original in choice["commitRequestIds"].as_array().ok_or_else(||Fault::new("DRAFT_EVIDENCE_INVALID"))?{
        loop{
            if source.cancelled(){return Err(Fault::new("CANCELLED_BEFORE_SUBMIT"));}source.current()?;
            let original=text(original)?;
            match source.lookup(original){
                Ok(Some(receipt))=>{let valid=receipt["requestId"]==original&&receipt["op"]=="document.commit"&&receipt["ok"]==true&&receipt["data"]["durable"]==true&&u64_string(&receipt["data"]["revision"]).is_ok_and(|n|n<=revision);if !valid{return Ok(false);}break;},
                Ok(None)=>{if source.pending(original)?{std::thread::sleep(Duration::from_millis(10));continue;}return Ok(false);},
                Err(f)if ["QUEUE_FULL","BUSY","NOT_READY"].contains(&f.code.as_str())=>std::thread::sleep(Duration::from_millis(10)),
                Err(f)=>return Err(f),
            }
        }
    }Ok(true)
}
fn run_capture(service:&Arc<SaveCoordinator>,request:&Value,handoff:&str,source:SourceRuntime,raw:&[u8],recovering:bool){
    let mut definitely_unsubmitted=!recovering;
    let result=(||->Result<()>{
        let original=parse(raw,2097152)?;
        if recovering{
            if source.has_owned(string(&original,"requestId")?)?{let receipt=source.call_bytes(raw,true)?;return captured_result(service,request,handoff,&source,&original,&receipt,recovering);}
            if let Some(receipt)=source.lookup(string(&original,"requestId")?)?{return captured_result(service,request,handoff,&source,&original,&receipt,recovering);}
            // 同进程仍有原task时只接原结果；跨重开排除旧writer后才允许原bytes重提。
            if source.pending(string(&original,"requestId")?)?{let receipt=source.call_bytes(raw,true)?;return captured_result(service,request,handoff,&source,&original,&receipt,recovering);}
        }
        definitely_unsubmitted=true;
        if !evidence(&source,request)?{return failed_capture(service,request,handoff,"DRAFT_EVIDENCE_INVALID",Value::Null);}
        source.current()?;
        let permitted=write(service,|db|{
            let rows=db.query("SELECT i.state,i.cancel_requested,r.status FROM save_capture_intents i JOIN save_requests r ON r.request_id=i.origin_request_id AND r.principal_scope_id=i.principal_scope_id WHERE i.handoff_id=?",&[json!(handoff)])?;
            need(rows.len()==1,"JOB_STORE_CORRUPT")?;if rows[0][1]==1{return Ok(false);}
            need(rows[0][0]=="capturing"&&["pending","unknown"].contains(&rows[0][2].as_str().unwrap_or("")),"HANDOFF_CONFLICT")?;
            db.run("UPDATE save_requests SET status='pending',updated_at_ms=? WHERE principal_scope_id=? AND request_id=?",&[json!(crate::artifact_store::now_ms()),json!(store::PRINCIPAL),request["requestId"].clone()])?;
            db.run("UPDATE save_core_operations SET state='submitted',updated_at_ms=? WHERE core_request_id=? AND state IN('prepared','unknown')",&[json!(crate::artifact_store::now_ms()),original["requestId"].clone()])?;Ok(true)
        })?;
        if !permitted||source.cancelled(){return cancel_before_capture(service,request,handoff);}
        definitely_unsubmitted=false;
        let receipt=source.call_bytes(raw,true)?;captured_result(service,request,handoff,&source,&original,&receipt,recovering)
    })();
    if let Err(f)=result{
        if f.code=="CORE_RETAIN_FAILED"{let _=fail_recover_controls(service,handoff);}
        if f.code=="CANCELLED_BEFORE_SUBMIT"||(definitely_unsubmitted&&source.cancelled()){if cancel_before_capture(service,request,handoff).is_err(){mark_unknown(service,handoff,"reconcile_capture");}}
        else{mark_unknown(service,handoff,"reconcile_capture");service.finish(request,service.error(request,if ["SESSION_CHANGED","SESSION_REQUIRED","NOT_READY"].contains(&f.code.as_str()){"NEEDS_PROJECT"}else{"TIMEOUT"},"submitted_unknown",json!(handoff)));}
    }
    active_done(service,handoff);
}
fn failed_capture(service:&SaveCoordinator,request:&Value,handoff:&str,code:&str,core:Value)->Result<()> {
    let response=store::failure(request,code,"known_failure",json!(handoff),service.jobs.store_identity().map(Value::String).unwrap_or(Value::Null),core);
    write(service,|db|{db.run("UPDATE save_capture_intents SET state=CASE WHEN cancel_requested=1 THEN 'cancelled' ELSE 'failed' END,recovery='none',last_error_json=?,updated_at_ms=? WHERE handoff_id=?",&[json!(store::encoded(&json!({"code":code,"messageKey":format!("save.{code}")}))?),json!(crate::artifact_store::now_ms()),json!(handoff)])?;complete(db,request,&response)})?;
    service.finish(request,response);finish_controls(service,handoff)
}
fn cancel_before_capture(service:&SaveCoordinator,request:&Value,handoff:&str)->Result<()> {
    // 没有提交的capture没有consumer；不虚构snapshot.release或Core取消回执。
    let response=service.error(request,"HANDOFF_CONFLICT","known_failure",json!(handoff));
    write(service,|db|{db.run("UPDATE save_capture_intents SET state='cancelled',cancel_requested=1,recovery='none',updated_at_ms=? WHERE handoff_id=? AND snapshot_json IS NULL",&[json!(crate::artifact_store::now_ms()),json!(handoff)])?;complete(db,request,&response)})?;service.finish(request,response);finish_controls(service,handoff)
}
fn captured_result(service:&SaveCoordinator,request:&Value,handoff:&str,source:&SourceRuntime,original:&Value,receipt:&Value,refresh:bool)->Result<()> {
    need(receipt["requestId"]==original["requestId"]&&receipt["op"]=="snapshot.capture","CORE_CONTRACT_VIOLATION")?;
    let effect_unknown=crate::source_runtime::effect_unknown(receipt);
    write(service,|db|db.run("UPDATE save_core_operations SET state=?,result_json=?,updated_at_ms=? WHERE core_request_id=?",&[json!(if effect_unknown{"unknown"}else{"known"}),json!(store::encoded(receipt)?),json!(crate::artifact_store::now_ms()),original["requestId"].clone()]))?;
    if effect_unknown{return Err(unknown(Fault::new("CORE_EFFECT_UNKNOWN")));}
    if receipt["ok"]!=true{let core=receipt["error"]["code"].clone();let code=if core=="REVISION_CONFLICT"||core=="VERSION_MISMATCH"{"REVISION_CONFLICT"}else{"CORE_FAILURE"};return failed_capture(service,request,handoff,code,core);}
    let(snapshot,consumer)=snapshot_from(receipt,&source.context)?;need(snapshot["headRevision"]==request["params"]["expectedRevision"],"CORE_CONTRACT_VIOLATION")?;
    let response=store::reply(request,json!({"handoffId":handoff,"snapshot":snapshot}));
    let cancelled=write(service,|db|{
        let rows=db.query("SELECT planned_owner_id,cancel_requested FROM save_capture_intents WHERE handoff_id=?",&[json!(handoff)])?;need(rows.len()==1,"JOB_STORE_CORRUPT")?;let owner=&rows[0][0];let now=crate::artifact_store::now_ms();
        let existing=db.query("SELECT snapshot_json,consumer_id,retain_request_id FROM snapshot_owners WHERE owner_id=?",&[owner.clone()])?;
        if existing.is_empty(){db.run("INSERT INTO snapshot_owners VALUES(?,NULL,?,'save_coordinator',?,?,?,NULL,'active',1,1,?,?)",&[owner.clone(),json!(source.context.binding_id),json!(store::encoded(&snapshot)?),json!(consumer),original["requestId"].clone(),json!(now),json!(now)])?;db.run("INSERT INTO save_owner_links VALUES(?,?,'capture')",&[json!(handoff),owner.clone()])?;}
        else{need(store::decoded(&existing[0][0])?==snapshot&&existing[0][1]==consumer&&existing[0][2]==original["requestId"],"JOB_STORE_CORRUPT")?;}
        let old=db.query("SELECT handoff_id FROM save_handoffs WHERE handoff_id=?",&[json!(handoff)])?;
        if old.is_empty(){db.run("INSERT INTO save_handoffs VALUES(?,?,?,?,?,'captured',NULL,NULL)",&[json!(handoff),json!(store::PRINCIPAL),json!(source.context.binding_id),owner.clone(),json!(store::encoded(&snapshot)?)])?;}
        db.run("UPDATE save_capture_intents SET snapshot_json=?,current_owner_id=?,state=CASE WHEN cancel_requested=1 THEN 'cancel_pending' ELSE 'captured' END,recovery='none',last_error_json=NULL,updated_at_ms=? WHERE handoff_id=?",&[json!(store::encoded(&snapshot)?),owner.clone(),json!(now),json!(handoff)])?;complete(db,request,&response)?;Ok(rows[0][1]==1)
    })?;service.finish(request,response);
    if cancelled{release_all(service,handoff,source,true)?;}else if refresh{refresh_owner(service,handoff,source)?;}
    finish_controls(service,handoff)
}
fn mark_unknown(service:&SaveCoordinator,handoff:&str,recovery:&str){let pending=write(service,|db|{
    db.run("UPDATE save_capture_intents SET state=CASE WHEN state='handed_off' THEN state ELSE 'needs_project' END,recovery=?,updated_at_ms=? WHERE handoff_id=? AND state NOT IN('cancelled','failed')",&[json!(recovery),json!(crate::artifact_store::now_ms()),json!(handoff)])?;
    db.run("UPDATE save_requests SET status='unknown',updated_at_ms=? WHERE handoff_id=? AND status='pending'",&[json!(crate::artifact_store::now_ms()),json!(handoff)])?;
    db.run("UPDATE save_core_operations SET state='unknown',updated_at_ms=? WHERE handoff_id=? AND state='submitted'",&[json!(crate::artifact_store::now_ms()),json!(handoff)])?;
    db.query("SELECT request_json FROM save_requests WHERE handoff_id=? AND status='unknown'",&[json!(handoff)])
});if let Ok(rows)=pending{for row in rows{if let Ok(request)=store::decoded(&row[0]){service.finish(&request,service.error(&request,"NEEDS_PROJECT","submitted_unknown",json!(handoff)));}}}}

fn finish_controls(service:&SaveCoordinator,handoff:&str)->Result<()> {
    let responses=write(service,|db|{
        let current=store::handoff(db,handoff)?;let rows=db.query("SELECT request_json FROM save_requests WHERE handoff_id=? AND method<>'save.capture' AND status IN('pending','unknown')",&[json!(handoff)])?;let mut result=Vec::new();
        for row in rows{let request=store::decoded(&row[0])?;let method=text(&request["method"])?;
            let response=if method=="save.handoff.cancel"&&current["state"]=="HANDED_OFF"{store::failure(&request,"TOO_LATE","known_failure",json!(handoff),service.jobs.store_identity().map(Value::String).unwrap_or(Value::Null),Value::Null)}else{store::reply(&request,current.clone())};complete(db,&request,&response)?;result.push((request,response));}Ok(result)
    })?;for(request,response)in responses{service.finish(&request,response);}Ok(())
}

fn active_done(service:&SaveCoordinator,handoff:&str){if let Ok(mut active)=service.active.lock(){if let Some(run)=active.get_mut(handoff){if run.users>1{run.users-=1;}else{active.remove(handoff);}}}}
pub(crate) fn admit_control(service:&Arc<SaveCoordinator>,request:&Value,call:&Arc<Call>)->Result<()> {
    let handoff=string(&request["params"],"handoffId")?.to_owned();let cancelling=request["method"]=="save.handoff.cancel";
    let mut current=service.jobs.access(|j|store::handoff(&j.store.db,&handoff))?;call.bind(&handoff);
    if current["origin"]=="legacy_internal"&&!cancelling{
        let accepted_cancel=service.jobs.access(|j|{
            let rows=j.store.db.query("SELECT r.request_json,r.request_id,r.request_hash FROM save_requests r JOIN save_capture_intents i USING(handoff_id) WHERE r.handoff_id=? AND r.principal_scope_id=? AND r.method='save.handoff.cancel' AND i.origin_kind='legacy_internal' AND i.cancel_requested=1 AND i.principal_scope_id=r.principal_scope_id",&[json!(handoff),json!(store::PRINCIPAL)])?;
            for row in rows{let original=store::decoded(&row[0])?;crate::contracts::rpc(crate::contracts::RpcContract::Save,"save.handoff.cancel",false,&original)?;need(original["requestId"]==row[1]&&original["params"]["handoffId"]==handoff&&store::request_hash(&original)?==row[2],"JOB_STORE_CORRUPT")?;return Ok(true);}Ok(false)
        })?;need(current["cancelRequested"]==true&&accepted_cancel,"LEGACY_CONTEXT_MISSING")?;
    }
    let legacy_new=current["origin"]=="legacy_internal"&&service.jobs.access(|j|Ok(store::one(&j.store.db,"SELECT COUNT(*) FROM save_capture_intents WHERE handoff_id=?",&[json!(handoff)])?==0))?;
    if legacy_new{
        write(service,|db|{crate::save_legacy::materialize_cancel(db,&handoff)?;command_record(db,request,&handoff)})?;
        current=service.jobs.access(|j|store::handoff(&j.store.db,&handoff))?;
    }
    let unresolved_claim=!current["artifactJobId"].is_null()&&current["state"]!="HANDED_OFF";
    let terminal=["CANCELLED","FAILED"].contains(&current["state"].as_str().unwrap_or(""));
    if (cancelling&&current["state"]=="HANDED_OFF")||current["state"]=="ARTIFACT_RETAINING"||unresolved_claim||terminal{
        let response=if cancelling&&current["state"]=="HANDED_OFF"{service.error(request,"TOO_LATE","known_failure",json!(handoff))}else if current["state"]=="ARTIFACT_RETAINING"||unresolved_claim{service.error(request,"HANDOFF_CONFLICT","known_failure",json!(handoff))}else{store::reply(request,current)};
        write(service,|db|{if !legacy_new{command_record(db,request,&handoff)?;}complete(db,request,&response)})?;service.finish(request,response);return Ok(());
    }
    let cancel={let mut active=service.active.lock().map_err(|_|unknown(Fault::new("INTERNAL_ERROR")))?;
        if !cancelling&&active.contains_key(&handoff){
            drop(active);let response=service.error(request,"HANDOFF_CONFLICT","known_failure",json!(handoff));write(service,|db|{command_record(db,request,&handoff)?;complete(db,request,&response)})?;service.finish(request,response);return Ok(());
        }
        let flag=active.get(&handoff).map(|a|a.cancel.clone()).unwrap_or_else(||Arc::new(AtomicBool::new(cancelling)));
        write(service,|db|{
            if !legacy_new{command_record(db,request,&handoff)?;}
            if cancelling{need(current["state"]!="ARTIFACT_RETAINING","HANDOFF_CONFLICT")?;db.run("UPDATE save_capture_intents SET cancel_requested=1,state='cancel_pending',updated_at_ms=? WHERE handoff_id=? AND state<>'handed_off'",&[json!(crate::artifact_store::now_ms()),json!(handoff)])?;}
            Ok(())
        })?;
        if cancelling{flag.store(true,Ordering::Release);}if let Some(run)=active.get_mut(&handoff){run.users+=1;}else{active.insert(handoff.clone(),Active{cancel:flag.clone(),users:1});}flag
    };
    let acquired=(||->Result<SourceRuntime>{let source=SourceRuntime::acquire(service.jobs.host.clone(),string(&current,"projectId")?,string(&current,"branchId")?,cancel)?;validate_context(&source.context)?;service.jobs.access(|j|matching_origin(&j.store.db,&handoff,&source.context))?;write(service,|db|bind_source(db,&source.context))?;Ok(source)})();
    let source=match acquired{Ok(s)=>s,Err(_)=>{active_done(service,&handoff);mark_unknown(service,&handoff,if cancelling{"reconcile_release"}else{"awaiting_project"});service.finish(request,service.error(request,"NEEDS_PROJECT","submitted_unknown",json!(handoff)));return Ok(());}};
    let(s,r,h)=(service.clone(),request.clone(),handoff.clone());
    if let Err(f)=service.jobs.enqueue(false,true,Box::new(move||run_control(&s,&r,&h,source))){active_done(service,&handoff);mark_unknown(service,&handoff,"awaiting_project");return Err(unknown(f));}Ok(())
}
fn run_control(service:&Arc<SaveCoordinator>,request:&Value,handoff:&str,source:SourceRuntime){
    let result=(||->Result<bool>{
        let current=service.jobs.access(|j|store::handoff(&j.store.db,handoff))?;
        if ["CANCELLED","FAILED"].contains(&current["state"].as_str().unwrap_or("")){finish_controls(service,handoff)?;return Ok(false);}
        if current["snapshot"].is_null(){
            let(original,raw)=service.jobs.access(|j|{
                let rows=j.store.db.query("SELECT r.request_json,c.core_request_id,c.request_sha256 FROM save_capture_intents i JOIN save_requests r ON r.principal_scope_id=i.principal_scope_id AND r.request_id=i.origin_request_id JOIN save_core_operations c ON c.handoff_id=i.handoff_id AND c.operation='snapshot.capture' WHERE i.handoff_id=?",&[json!(handoff)])?;
                need(rows.len()==1,"LEGACY_CONTEXT_MISSING")?;let row=&rows[0];let raw=j.store.db.read_blob("SELECT request_utf8 FROM save_core_operations WHERE core_request_id=?",&[row[1].clone()])?.ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))?;
                need(row[2]==format!("sha256:{:x}",Sha256::digest(&raw)),"JOB_STORE_CORRUPT")?;Ok((store::decoded(&row[0])?,raw))
            })?;
            write(service,|db|db.run("UPDATE save_capture_intents SET state=CASE WHEN cancel_requested=1 THEN 'cancel_pending' ELSE 'capturing' END,recovery='reconcile_capture',updated_at_ms=? WHERE handoff_id=?",&[json!(crate::artifact_store::now_ms()),json!(handoff)]))?;
            // run_capture负责本次run的计数和原capture回执；不为恢复另建capture ID。
            run_capture(service,&original,handoff,source,&raw,true);return Ok(true);
        }
        if current["origin"]=="legacy_internal"{reconcile_legacy(service,handoff,&source)?;}
        if current["cancelRequested"]==true{release_all(service,handoff,&source,true)?;}
        else if current["state"]=="HANDED_OFF"{release_all(service,handoff,&source,false)?;}
        else{refresh_owner(service,handoff,&source)?;}
        finish_controls(service,handoff)?;Ok(false)
    })();
    match result{Ok(true)=>return,Ok(false)=>{},Err(f)=>{if f.code=="CORE_RETAIN_FAILED"{let _=fail_recover_controls(service,handoff);}mark_unknown(service,handoff,if request["method"]=="save.handoff.cancel"{"reconcile_release"}else{"refresh_owner"});service.finish(request,service.error(request,"NEEDS_PROJECT","submitted_unknown",json!(handoff)));}}
    active_done(service,handoff);
}
struct CoreOperation {request:Value,raw:Vec<u8>,state:String,result:Value}
fn load_operation(service:&SaveCoordinator,core:&str)->Result<CoreOperation>{service.jobs.access(|j|{
    let rows=j.store.db.query("SELECT state,result_json,request_sha256 FROM save_core_operations WHERE core_request_id=?",&[json!(core)])?;need(rows.len()==1,"JOB_STORE_CORRUPT")?;
    let raw=j.store.db.read_blob("SELECT request_utf8 FROM save_core_operations WHERE core_request_id=?",&[json!(core)])?.ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))?;
    need(rows[0][2]==format!("sha256:{:x}",Sha256::digest(&raw)),"JOB_STORE_CORRUPT")?;let request=parse(&raw,2097152)?;need(request["requestId"]==core,"JOB_STORE_CORRUPT")?;
    Ok(CoreOperation{request,raw,state:text(&rows[0][0])?.into(),result:store::decoded(&rows[0][1])?})
})}
fn execute_operation(service:&SaveCoordinator,source:&SourceRuntime,core:&str)->Result<Value>{
    let operation=load_operation(service,core)?;
    need(operation.request["projectId"]==source.context.project_id&&operation.request["protocolVersion"]=="1.1"&&["snapshot.retain","snapshot.release"].contains(&operation.request["op"].as_str().unwrap_or("")),"JOB_STORE_CORRUPT")?;
    let receipt=if operation.state=="known"{operation.result}
    else{
        // prepared是本明确cleanup/refresh动作创建的子操作；capture绝不能从此通用路径派发。
        need(operation.request["op"]!="snapshot.capture","INTERNAL_ERROR")?;
        let known=if source.has_owned(core)?{Some(source.call_bytes(&operation.raw,false)?)}else if ["submitted","unknown"].contains(&operation.state.as_str()){source.lookup(core)?}else{None};
        if let Some(receipt)=known{receipt}else{
            write(service,|db|db.run("UPDATE save_core_operations SET state='submitted',updated_at_ms=? WHERE core_request_id=?",&[json!(crate::artifact_store::now_ms()),json!(core)]))?;
            source.call_bytes(&operation.raw,false)?
        }
    };
    need(receipt["requestId"]==core&&receipt["op"]==operation.request["op"]&&receipt["ok"].is_boolean(),"CORE_CONTRACT_VIOLATION")?;
    let effect_unknown=crate::source_runtime::effect_unknown(&receipt);
    write(service,|db|db.run("UPDATE save_core_operations SET state=?,result_json=?,updated_at_ms=? WHERE core_request_id=?",&[json!(if effect_unknown{"unknown"}else{"known"}),json!(store::encoded(&receipt)?),json!(crate::artifact_store::now_ms()),json!(core)]))?;
    if effect_unknown{return Err(unknown(Fault::new("CORE_EFFECT_UNKNOWN")));}Ok(receipt)
}
fn release_one(service:&SaveCoordinator,handoff:&str,source:&SourceRuntime,owner:&str)->Result<()> {
    service.jobs.access(|j|store::verify_owner(&j.store.db,handoff,owner))?;
    resolve_owner(service,handoff,source,owner)?;
    if legacy_release_without_bytes(service,handoff,source,owner)?{return Ok(());}
    let core=write(service,|db|{
        let rows=db.query("SELECT consumer_id,release_request_id,state,owner_role FROM snapshot_owners WHERE owner_id=?",&[json!(owner)])?;need(rows.len()==1&&rows[0][3]=="save_coordinator","JOB_STORE_CORRUPT")?;
        if rows[0][2]=="released"{return Ok(None);}
        let consumer=text(&rows[0][0])?;need(uuid(consumer),"JOB_STORE_CORRUPT")?;
        if let Some(core)=rows[0][1].as_str(){return Ok(Some(core.to_owned()));}
        let core=id();let request=source.request("snapshot.release",&core,json!({"consumerId":consumer}),None);let raw=serde_json::to_vec(&request).map_err(|_|Fault::new("INTERNAL_ERROR"))?;
        core_record(db,handoff,owner,&source.context.binding_id,&request,&raw)?;
        db.run("UPDATE snapshot_owners SET release_request_id=?,state='release_pending',updated_at_ms=? WHERE owner_id=?",&[json!(core),json!(crate::artifact_store::now_ms()),json!(owner)])?;Ok(Some(core))
    })?;
    if let Some(core)=core{let operation=load_operation(service,&core)?;let consumer=service.jobs.access(|j|store::one(&j.store.db,"SELECT consumer_id FROM snapshot_owners WHERE owner_id=?",&[json!(owner)]))?;
        need(operation.request["op"]=="snapshot.release"&&operation.request["params"]["consumerId"]==consumer,"JOB_STORE_CORRUPT")?;let receipt=execute_operation(service,source,&core)?;
        // released=false仍证明这个指定consumer此刻不存在；不推断过去由谁释放。
        need(receipt["ok"]==true&&receipt["data"]["released"].is_boolean(),"CORE_RELEASE_FAILED")?;
        write(service,|db|db.run("UPDATE snapshot_owners SET state='released',source_needed=0,bridge_closed=1,updated_at_ms=? WHERE owner_id=?",&[json!(crate::artifact_store::now_ms()),json!(owner)]))?;
    }Ok(())
}
fn release_all(service:&SaveCoordinator,handoff:&str,source:&SourceRuntime,cancel:bool)->Result<()> {
    let owners=service.jobs.access(|j|j.store.db.query("SELECT o.owner_id FROM save_owner_links l JOIN snapshot_owners o USING(owner_id) WHERE l.handoff_id=? AND o.owner_role='save_coordinator' AND o.state<>'released' AND NOT EXISTS(SELECT 1 FROM save_legacy_core_observations v WHERE v.handoff_id=l.handoff_id AND v.owner_id=o.owner_id AND v.creation_verdict='not_created' AND v.no_future_submission=1) ORDER BY o.created_at_ms,o.owner_id",&[json!(handoff)]))?;
    for row in owners{release_one(service,handoff,source,text(&row[0])?)?;}
    write(service,|db|{
        if cancel{db.run("UPDATE save_capture_intents SET state='cancelled',cancel_requested=1,recovery='none',last_error_json=NULL,updated_at_ms=? WHERE handoff_id=? AND state<>'handed_off'",&[json!(crate::artifact_store::now_ms()),json!(handoff)])?;db.run("UPDATE save_handoffs SET state='cancelled' WHERE handoff_id=? AND state<>'handed_off'",&[json!(handoff)])?;}
        else{db.run("UPDATE save_capture_intents SET recovery='none',updated_at_ms=? WHERE handoff_id=?",&[json!(crate::artifact_store::now_ms()),json!(handoff)])?;}
        Ok(())
    })
}
fn refresh_owner(service:&SaveCoordinator,handoff:&str,source:&SourceRuntime)->Result<()> {
    let historical=service.jobs.access(|j|j.store.db.query("SELECT o.owner_id,o.retain_request_id,o.snapshot_json FROM save_owner_links l JOIN snapshot_owners o USING(owner_id) WHERE l.handoff_id=? AND l.role='recovery_current' AND o.state IN('retain_pending','unknown') AND o.binding_id<>?",&[json!(handoff),json!(source.context.binding_id)]))?;
    need(historical.len()<=1,"JOB_STORE_CORRUPT")?;
    for row in historical{
        let receipt=execute_operation(service,source,text(&row[1])?)?;
        if receipt["ok"]==true{
            let(snapshot,consumer)=snapshot_from(&receipt,&source.context)?;need(snapshot==store::decoded(&row[2])?,"SNAPSHOT_MISMATCH")?;
            // 旧代次成功只证明曾创建，保留unknown事实；先对账，再为当前run创建独立fresh retain。
            write(service,|db|{db.run("UPDATE snapshot_owners SET consumer_id=?,state='unknown',updated_at_ms=? WHERE owner_id=?",&[json!(consumer),json!(crate::artifact_store::now_ms()),row[0].clone()])?;db.run("UPDATE save_owner_links SET role='replaced' WHERE handoff_id=? AND owner_id=?",&[json!(handoff),row[0].clone()])})?;
        }else{
            write(service,|db|{db.run("UPDATE snapshot_owners SET state='released',source_needed=0,bridge_closed=1,updated_at_ms=? WHERE owner_id=?",&[json!(crate::artifact_store::now_ms()),row[0].clone()])?;db.run("UPDATE save_owner_links SET role='replaced' WHERE handoff_id=? AND owner_id=?",&[json!(handoff),row[0].clone()])})?;
        }
    }

    let(current,owner,core)=write(service,|db|{
        let current=store::handoff(db,handoff)?;need(current["snapshot"].is_object()&&current["state"]!="HANDED_OFF"&&current["cancelRequested"]==false,"HANDOFF_CONFLICT")?;
        bind_source(db,&source.context)?;
        // 一个未决fresh retain必须先按原ID对账；未知时不分配第三个owner。
        let pending=db.query("SELECT o.owner_id,o.retain_request_id FROM save_owner_links l JOIN snapshot_owners o USING(owner_id) WHERE l.handoff_id=? AND l.role='recovery_current' AND o.state IN('retain_pending','unknown') ORDER BY o.created_at_ms,o.owner_id",&[json!(handoff)])?;
        need(pending.len()<=1,"JOB_STORE_CORRUPT")?;if let Some(row)=pending.first(){return Ok((current,text(&row[0])?.to_owned(),text(&row[1])?.to_owned()));}
        let(owner,core)=(id(),id());let request=source.request("snapshot.retain",&core,json!({"snapshotId":current["snapshot"]["snapshotId"],"purpose":current["purpose"]}),None);let raw=serde_json::to_vec(&request).map_err(|_|Fault::new("INTERNAL_ERROR"))?;
        let now=crate::artifact_store::now_ms();db.run("INSERT INTO snapshot_owners VALUES(?,NULL,?,'save_coordinator',?,NULL,?,NULL,'retain_pending',1,1,?,?)",&[json!(owner),json!(source.context.binding_id),json!(store::encoded(&current["snapshot"])?),json!(core),json!(now),json!(now)])?;
        db.run("INSERT INTO save_owner_links VALUES(?,?,'recovery_current')",&[json!(handoff),json!(owner)])?;core_record(db,handoff,&owner,&source.context.binding_id,&request,&raw)?;
        db.run("UPDATE save_capture_intents SET state='needs_project',recovery='refresh_owner',updated_at_ms=? WHERE handoff_id=?",&[json!(now),json!(handoff)])?;Ok((current,owner,core))
    })?;
    let operation=load_operation(service,&core)?;need(operation.request["op"]=="snapshot.retain"&&operation.request["params"]["snapshotId"]==current["snapshot"]["snapshotId"]&&operation.request["params"]["purpose"]==current["purpose"],"JOB_STORE_CORRUPT")?;
    let receipt=execute_operation(service,source,&core)?;
    if receipt["ok"]!=true{
        // 此处已排除commit不明：权威业务失败没有新consumer，结束该未决owner并保存真实Core原因。
        let code=receipt["error"]["code"].as_str().ok_or_else(||Fault::new("CORE_CONTRACT_VIOLATION"))?;
        write(service,|db|{db.run("UPDATE snapshot_owners SET state='released',source_needed=0,bridge_closed=1,updated_at_ms=? WHERE owner_id=?",&[json!(crate::artifact_store::now_ms()),json!(owner)])?;
            db.run("UPDATE save_owner_links SET role='replaced' WHERE handoff_id=? AND owner_id=?",&[json!(handoff),json!(owner)])?;
            db.run("UPDATE save_capture_intents SET state='needs_project',recovery='refresh_owner',last_error_json=?,updated_at_ms=? WHERE handoff_id=?",&[json!(store::encoded(&json!({"code":code,"messageKey":format!("core.{code}")}))?),json!(crate::artifact_store::now_ms()),json!(handoff)])
        })?;return Err(Fault::new("CORE_RETAIN_FAILED"));
    }let(snapshot,consumer)=snapshot_from(&receipt,&source.context)?;need(snapshot==current["snapshot"],"SNAPSHOT_MISMATCH")?;
    let cancelled=write(service,|db|{
        db.run("UPDATE snapshot_owners SET consumer_id=?,state='active',updated_at_ms=? WHERE owner_id=?",&[json!(consumer),json!(crate::artifact_store::now_ms()),json!(owner)])?;
        db.run("UPDATE save_owner_links SET role='replaced' WHERE handoff_id=? AND owner_id<>?",&[json!(handoff),json!(owner)])?;
        db.run("UPDATE save_capture_intents SET current_owner_id=?,state=CASE WHEN cancel_requested=1 THEN 'cancel_pending' ELSE 'captured' END,recovery='reconcile_release',last_error_json=NULL,updated_at_ms=? WHERE handoff_id=?",&[json!(owner),json!(crate::artifact_store::now_ms()),json!(handoff)])?;
        db.run("UPDATE save_handoffs SET owner_id=?,state='captured' WHERE handoff_id=?",&[json!(owner),json!(handoff)])?;
        Ok(store::one(db,"SELECT cancel_requested FROM save_capture_intents WHERE handoff_id=?",&[json!(handoff)])?==1)
    })?;
    if cancelled{return release_all(service,handoff,source,true);}
    let old=service.jobs.access(|j|j.store.db.query("SELECT o.owner_id FROM save_owner_links l JOIN snapshot_owners o USING(owner_id) WHERE l.handoff_id=? AND o.owner_id<>? AND o.state<>'released' ORDER BY o.created_at_ms,o.owner_id",&[json!(handoff),json!(owner)]))?;
    for row in old{release_one(service,handoff,source,text(&row[0])?)?;}
    write(service,|db|db.run("UPDATE save_capture_intents SET recovery='none',updated_at_ms=? WHERE handoff_id=?",&[json!(crate::artifact_store::now_ms()),json!(handoff)]))
}

fn legacy_observation(service:&SaveCoordinator,handoff:&str,owner:&str,source:&SourceRuntime,target:&str,query:&str,envelope:&Value,verdict:&str,no_future:bool)->Result<()> {
    let raw=store::encoded(envelope)?;write(service,|db|db.run("INSERT INTO save_legacy_core_observations VALUES(?,?,?,?,?,?,?,?,?,?,?)",&[json!(id()),json!(handoff),json!(owner),json!(source.context.binding_id),json!(target),json!(query),json!(raw),json!(format!("sha256:{:x}",Sha256::digest(raw.as_bytes()))),json!(verdict),json!(if no_future{1}else{0}),json!(crate::artifact_store::now_ms())]))
}
fn reconcile_legacy(service:&SaveCoordinator,handoff:&str,source:&SourceRuntime)->Result<()> {
    let owners=service.jobs.access(|j|j.store.db.query("SELECT o.owner_id,o.consumer_id,o.retain_request_id,o.snapshot_json,o.state FROM save_owner_links l JOIN snapshot_owners o USING(owner_id) WHERE l.handoff_id=? AND o.owner_role='save_coordinator'",&[json!(handoff)]))?;
    for row in owners{
        if row[4]=="released"{continue;}let(owner,target)=(text(&row[0])?,text(&row[2])?);need(uuid(target),"LEGACY_CONTEXT_MISSING")?;
        loop{
            let(query,envelope,result)=source.lookup_observed(target)?;
            if let Some(receipt)=result{
                let(snapshot,consumer)=snapshot_from(&receipt,&source.context)?;need(snapshot==store::decoded(&row[3])?&&(row[1].is_null()||row[1]==consumer),"LEGACY_CONTEXT_MISSING")?;
                legacy_observation(service,handoff,owner,source,target,&query,&envelope,"created",true)?;
                write(service,|db|db.run("UPDATE snapshot_owners SET consumer_id=?,state=CASE WHEN release_request_id IS NULL THEN 'active' ELSE 'release_pending' END,updated_at_ms=? WHERE owner_id=?",&[json!(consumer),json!(crate::artifact_store::now_ms()),json!(owner)]))?;break;
            }
            if source.pending(target)?{legacy_observation(service,handoff,owner,source,target,&query,&envelope,"unresolved",false)?;std::thread::sleep(Duration::from_millis(10));continue;}
            if row[1].is_null(){
                // 此兼容入口没有创建请求dispatcher，旧writer已由真实同源重开排除；不造release回执。
                legacy_observation(service,handoff,owner,source,target,&query,&envelope,"not_created",true)?;
                write(service,|db|db.run("UPDATE save_capture_intents SET current_owner_id=NULL,recovery='none',updated_at_ms=? WHERE handoff_id=? AND current_owner_id=?",&[json!(crate::artifact_store::now_ms()),json!(handoff),json!(owner)]))?;
            }else{legacy_observation(service,handoff,owner,source,target,&query,&envelope,"unresolved",true)?;}
            break;
        }
    }Ok(())
}
fn legacy_release_without_bytes(service:&SaveCoordinator,handoff:&str,source:&SourceRuntime,owner:&str)->Result<bool>{
    let prior=service.jobs.access(|j|{
        let rows=j.store.db.query("SELECT o.release_request_id,o.state,i.origin_kind FROM snapshot_owners o JOIN save_owner_links l USING(owner_id) JOIN save_capture_intents i USING(handoff_id) WHERE l.handoff_id=? AND o.owner_id=?",&[json!(handoff),json!(owner)])?;need(rows.len()==1,"JOB_STORE_CORRUPT")?;
        if rows[0][1]=="released"{return Ok(None);}
        if rows[0][2]=="legacy_internal"&&!rows[0][0].is_null()&&store::one(&j.store.db,"SELECT COUNT(*) FROM save_core_operations WHERE core_request_id=?",&[rows[0][0].clone()])?==0{return Ok(Some(text(&rows[0][0])?.to_owned()));}Ok(None)
    })?;
    let Some(target)=prior else{return Ok(false);};let(query,envelope,result)=source.lookup_observed(&target)?;
    legacy_observation(service,handoff,owner,source,&target,&query,&envelope,"unresolved",false)?;
    let receipt=result.ok_or_else(||Fault::new("LEGACY_CONTEXT_MISSING"))?;
    need(receipt["requestId"]==target&&receipt["op"]=="snapshot.release"&&receipt["ok"]==true&&receipt["data"]["released"].is_boolean(),"LEGACY_CONTEXT_MISSING")?;
    write(service,|db|db.run("UPDATE snapshot_owners SET state='released',source_needed=0,bridge_closed=1,updated_at_ms=? WHERE owner_id=?",&[json!(crate::artifact_store::now_ms()),json!(owner)]))?;Ok(true)
}
fn resolve_owner(service:&SaveCoordinator,handoff:&str,source:&SourceRuntime,owner:&str)->Result<()> {
    let row=service.jobs.access(|j|{let rows=j.store.db.query("SELECT consumer_id,retain_request_id,state,snapshot_json FROM snapshot_owners WHERE owner_id=?",&[json!(owner)])?;need(rows.len()==1,"JOB_STORE_CORRUPT")?;Ok(rows[0].clone())})?;
    if !row[0].is_null()||row[2]=="released"{return Ok(());}
    let receipt=execute_operation(service,source,text(&row[1])?)?;
    if receipt["ok"]!=true{
        // 原retain权威失败，没有consumer可释放；只终结该owner，不伪造Core release。
        return write(service,|db|db.run("UPDATE snapshot_owners SET state='released',source_needed=0,bridge_closed=1,updated_at_ms=? WHERE owner_id=?",&[json!(crate::artifact_store::now_ms()),json!(owner)]));
    }
    let(snapshot,consumer)=snapshot_from(&receipt,&source.context)?;need(snapshot==store::decoded(&row[3])?,"SNAPSHOT_MISMATCH")?;
    write(service,|db|db.run("UPDATE snapshot_owners SET consumer_id=?,state='active',updated_at_ms=? WHERE owner_id=?",&[json!(consumer),json!(crate::artifact_store::now_ms()),json!(owner)]))?;
    let _=handoff;Ok(())
}

fn fail_recover_controls(service:&SaveCoordinator,handoff:&str)->Result<()> {
    let replies=write(service,|db|{let current=store::handoff(db,handoff)?;let core=current["lastError"]["code"].clone();
        let rows=db.query("SELECT request_json FROM save_requests WHERE handoff_id=? AND method='save.handoff.recover' AND status IN('pending','unknown')",&[json!(handoff)])?;let mut replies=Vec::new();
        for row in rows{let request=store::decoded(&row[0])?;let response=store::failure(&request,"CORE_FAILURE","known_failure",json!(handoff),service.jobs.store_identity().map(Value::String).unwrap_or(Value::Null),core.clone());complete(db,&request,&response)?;replies.push((request,response));}Ok(replies)
    })?;for(request,response)in replies{service.finish(&request,response);}Ok(())
}
