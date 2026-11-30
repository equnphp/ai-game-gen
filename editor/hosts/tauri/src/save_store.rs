// 保存交接的只读投影只读本主体；原始Core请求、consumer与owner从不进入公开结果。
use crate::{sqlite::Sqlite,wire::*,contracts::{rpc,RpcContract}};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
pub(crate) const PRINCIPAL:&str=crate::workspace::PRINCIPAL_ID;
pub(crate) fn encoded(value:&Value)->Result<String>{serde_json::to_string(value).map_err(|_|Fault::new("JOB_STORE_ERROR"))}
pub(crate) fn decoded(value:&Value)->Result<Value>{if value.is_null(){Ok(Value::Null)}else{parse(string_value(value)?.as_bytes(),8388608).map_err(|_|Fault::new("JOB_STORE_CORRUPT"))}}
fn string_value(value:&Value)->Result<&str>{value.as_str().ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))}
pub(crate) fn request_hash(request:&Value)->Result<String>{
    // Strict解析器按BTreeMap归一化每层键；不依赖Cargo是否合并启用preserve_order。
    let original=encoded(&json!({"method":request["method"],"params":request["params"]}))?;
    let canonical=parse(original.as_bytes(),262144)?;
    Ok(format!("sha256:{:x}",Sha256::digest(encoded(&canonical)?.as_bytes())))
}
pub(crate) fn one(db:&Sqlite,sql:&str,args:&[Value])->Result<Value>{let rows=db.query(sql,args)?;need(rows.len()==1&&rows[0].len()==1,"JOB_STORE_CORRUPT")?;Ok(rows[0][0].clone())}
pub(crate) fn reply(request:&Value,data:Value)->Value{json!({"protocolVersion":"1.0","requestId":request["requestId"],"ok":true,"data":data})}
pub(crate) fn failure(request:&Value,code:&str,outcome:&str,handoff:Value,store:Value,core:Value)->Value{
    let retryable=["TIMEOUT","QUEUE_FULL","NEEDS_PROJECT"].contains(&code);
    json!({"protocolVersion":"1.0","requestId":request["requestId"],"ok":false,"error":{"code":code,"messageKey":format!("save.{code}"),"retryable":retryable,"outcome":outcome,"handoffId":handoff,"storeId":store,"coreCode":core}})
}
pub(crate) fn existing(db:&Sqlite,request:&Value)->Result<Option<Value>>{
    let rows=db.query("SELECT method,request_hash,status,response_json FROM save_requests WHERE principal_scope_id=? AND request_id=?",&[json!(PRINCIPAL),request["requestId"].clone()])?;
    if rows.is_empty(){return Ok(None);}
    need(rows[0][0]==request["method"]&&rows[0][1]==request_hash(request)?,"IDEMPOTENCY_CONFLICT")?;
    if ["succeeded","failed"].contains(&rows[0][2].as_str().unwrap_or("")){
        let response=decoded(&rows[0][3])?;rpc(RpcContract::Save,string(request,"method")?,true,&response)?;need(response["requestId"]==request["requestId"]&&response["ok"]==(rows[0][2]=="succeeded"),"JOB_STORE_CORRUPT")?;return Ok(Some(response));
    }Ok(None)
}
pub(crate) fn lookup(db:&Sqlite,target:&Value)->Result<Value>{
    let rows=db.query("SELECT method,status,handoff_id,response_json FROM save_requests WHERE principal_scope_id=? AND request_id=?",&[json!(PRINCIPAL),target.clone()])?;
    if rows.is_empty(){return Ok(json!({"found":false,"targetRequestId":target}));}
    let row=&rows[0];let status=string_value(&row[1])?;
    if ["pending","unknown"].contains(&status){return Ok(json!({"found":true,"targetRequestId":target,"status":status,"method":row[0],"handoffId":row[2]}));}
    let response=decoded(&row[3])?;rpc(RpcContract::Save,string_value(&row[0])?,true,&response)?;
    need(response["requestId"]==*target&&["succeeded","failed"].contains(&status)&&response["ok"]==(status=="succeeded"),"JOB_STORE_CORRUPT")?;
    Ok(json!({"found":true,"targetRequestId":target,"status":status,"method":row[0],"handoffId":row[2],"originalReply":response}))
}
pub(crate) fn handoff(db:&Sqlite,id:&str)->Result<Value>{
    let rows=db.query("SELECT handoff_id,origin_kind,origin_request_id,project_id,branch_id,expected_revision_text,purpose,label,draft_choice_json,state,snapshot_json,current_owner_id,cancel_requested,artifact_request_id,artifact_job_id,recovery,last_error_json,handoff_ordinal FROM save_capture_intents WHERE handoff_id=? AND principal_scope_id=?",&[json!(id),json!(PRINCIPAL)])?;
    if rows.is_empty(){return crate::save_legacy::handoff(db,id);}

    let r=&rows[0];let state=string_value(&r[9])?;
    if !r[11].is_null(){verify_owner(db,id,string_value(&r[11])?)?;}
    let retention=if r[11].is_null(){
        if ["failed","cancelled"].contains(&state){"not_created"}else{
            let phases=db.query("SELECT state FROM save_core_operations WHERE handoff_id=? AND operation='snapshot.capture'",&[json!(id)])?;
            if phases.len()==1&&phases[0][0]=="prepared"{"not_created"}else if state=="capturing"{"capture_pending"}else{"unknown"}
        }
    }else{crate::save_legacy::retention(db,state,&r[11],&r[14])?};
    Ok(json!({"handoffId":r[0],"origin":r[1],"originRequestId":r[2],"projectId":r[3],"branchId":r[4],"expectedRevision":r[5],"purpose":r[6],"label":r[7],"draftChoice":decoded(&r[8])?,"state":state.to_ascii_uppercase(),"snapshot":decoded(&r[10])?,"retention":retention,"artifactRequestId":r[13],"artifactJobId":r[14],"recovery":r[15],"cancelRequested":r[12]==1,"createdOrdinal":r[17].as_i64().filter(|n|*n>=0).ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))?.to_string(),"lastError":decoded(&r[16])?}))
}
pub(crate) fn list(db:&Sqlite,params:&Value)->Result<Value>{
    crate::save_legacy::ready(db)?;
    let after=u64_string(&params["afterOrdinal"])?;if after>i64::MAX as u64{return Ok(json!({"items":[],"nextAfterOrdinal":params["afterOrdinal"],"pageComplete":true}));}
    let limit=params["limit"].as_u64().filter(|n|*n>=1&&*n<=100).ok_or_else(||Fault::new("INVALID_MESSAGE"))? as usize;
    let rows=db.query("SELECT handoff_id,handoff_ordinal FROM (SELECT i.handoff_id,i.handoff_ordinal,i.project_id FROM save_capture_intents i WHERE i.principal_scope_id=? UNION ALL SELECT h.handoff_id,l.handoff_ordinal,b.project_id FROM save_legacy_ordinals l JOIN save_handoffs h USING(handoff_id) JOIN source_bindings b ON b.binding_id=h.binding_id WHERE l.principal_scope_id=? AND h.principal_scope_id=l.principal_scope_id AND NOT EXISTS(SELECT 1 FROM save_capture_intents i WHERE i.handoff_id=h.handoff_id)) WHERE handoff_ordinal>? AND (? IS NULL OR project_id=?) ORDER BY handoff_ordinal LIMIT ?",&[json!(PRINCIPAL),json!(PRINCIPAL),json!(after),params["projectId"].clone(),params["projectId"].clone(),json!(limit+1)])?;
    let mut items=Vec::new();let mut next=params["afterOrdinal"].clone();let mut complete=rows.len()<=limit;
    for row in rows.iter().take(limit){
        let item=handoff(db,string_value(&row[0])?)?;let mut candidate=items.clone();candidate.push(item.clone());
        // 留足固定envelope/游标开销；字节截断不推进到没有返回的那一项。
        if serde_json::to_vec(&candidate).map_err(|_|Fault::new("JOB_STORE_CORRUPT"))?.len()>1048576-2048{need(!items.is_empty(),"LIMIT_EXCEEDED")?;complete=false;break;}
        items.push(item);next=json!(row[1].as_i64().filter(|n|*n>0).ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))?.to_string());
    }
    Ok(json!({"items":items,"nextAfterOrdinal":next,"pageComplete":complete}))
}

// 清理只能作用于本handoff可证明独占的Save owner；跨代次允许同root，不允许借另一工程的consumer。
pub(crate) fn verify_owner(db:&Sqlite,handoff:&str,owner:&str)->Result<()> {
    let rows=db.query("SELECT o.owner_role,o.job_id,o.snapshot_json,b.principal_scope_id,b.workspace_id,b.directory_name,b.project_id,b.branch_id,i.snapshot_json,ob.directory_name,ob.workspace_id,i.project_id,i.branch_id,o.consumer_id,o.state FROM snapshot_owners o JOIN source_bindings b ON b.binding_id=o.binding_id JOIN save_owner_links l ON l.owner_id=o.owner_id JOIN save_capture_intents i ON i.handoff_id=l.handoff_id JOIN source_bindings ob ON ob.binding_id=i.binding_id WHERE o.owner_id=? AND i.handoff_id=? AND i.principal_scope_id=?",&[json!(owner),json!(handoff),json!(PRINCIPAL)])?;
    need(rows.len()==1,"JOB_STORE_CORRUPT")?;let r=&rows[0];
    need(r[0]=="save_coordinator"&&r[1].is_null()&&r[3]==PRINCIPAL&&r[4]==crate::workspace::WORKSPACE_ID&&r[4]==r[10]&&r[5]==r[9]&&r[6]==r[11]&&r[7]==r[12]&&decoded(&r[2])?==decoded(&r[8])?,"HANDOFF_CONFLICT")?;
    need(one(db,"SELECT COUNT(*) FROM save_owner_links WHERE owner_id=?",&[json!(owner)])?==1,"HANDOFF_CONFLICT")?;
    need(r[13].is_null()||r[13].as_str().is_some_and(uuid),"JOB_STORE_CORRUPT")?;
    if ["active","release_pending"].contains(&r[14].as_str().unwrap_or("")){need(!r[13].is_null(),"JOB_STORE_CORRUPT")?;}Ok(())
}
