// legacy兼容层只在持单写lease的打开维护阶段分配序号；公开读取绝不回填或创建intent。
use crate::{sqlite::Sqlite,save_store as store,wire::*};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
pub(crate) const DDL:&str=include_str!("save/contracts/legacy-extension-v1.sql");
pub(crate) fn hash()->String{format!("sha256:{:x}",Sha256::digest(DDL.as_bytes()))}
fn count(db:&Sqlite,sql:&str)->Result<i64>{store::one(db,sql,&[])?.as_i64().filter(|n|*n>=0).ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))}
pub(crate) fn maintain(db:&Sqlite,install:bool)->Result<()> {
    if install{db.exec(DDL)?;}
    need(count(db,"SELECT COUNT(*) FROM save_capture_intents WHERE handoff_ordinal<=0")?==0,"JOB_STORE_CORRUPT")?;
    need(count(db,"SELECT COUNT(*) FROM save_capture_intents i LEFT JOIN save_handoffs h USING(handoff_id) WHERE i.origin_kind='legacy_internal' AND (h.handoff_id IS NULL OR h.principal_scope_id<>i.principal_scope_id)")?==0,"JOB_STORE_CORRUPT")?;
    let counter=count(db,"SELECT next_handoff_ordinal FROM save_service_meta WHERE singleton=1")?;
    let imax=count(db,"SELECT COALESCE(MAX(handoff_ordinal),0) FROM save_capture_intents")?;let lmax=count(db,"SELECT COALESCE(MAX(handoff_ordinal),0) FROM save_legacy_ordinals")?;let mut high=counter.max(imax).max(lmax);
    let missing=count(db,"SELECT COUNT(*) FROM save_handoffs h WHERE NOT EXISTS(SELECT 1 FROM save_capture_intents i WHERE i.handoff_id=h.handoff_id) AND NOT EXISTS(SELECT 1 FROM save_legacy_ordinals l WHERE l.handoff_id=h.handoff_id)")?;
    need(high.checked_add(missing).is_some(),"LIMIT_EXCEEDED")?;let now=crate::artifact_store::now_ms();
    db.run("INSERT INTO save_legacy_ordinals SELECT i.handoff_id,i.principal_scope_id,i.handoff_ordinal,? FROM save_capture_intents i WHERE i.origin_kind='legacy_internal' AND NOT EXISTS(SELECT 1 FROM save_legacy_ordinals l WHERE l.handoff_id=i.handoff_id)",&[json!(now)])?;
    let mut after=String::new();loop{
        let rows=db.query("SELECT h.handoff_id,h.principal_scope_id FROM save_handoffs h WHERE h.handoff_id COLLATE BINARY>? AND NOT EXISTS(SELECT 1 FROM save_capture_intents i WHERE i.handoff_id=h.handoff_id) AND NOT EXISTS(SELECT 1 FROM save_legacy_ordinals l WHERE l.handoff_id=h.handoff_id) ORDER BY h.handoff_id COLLATE BINARY LIMIT 256",&[json!(after)])?;
        if rows.is_empty(){break;}for row in rows{high=high.checked_add(1).ok_or_else(||Fault::new("LIMIT_EXCEEDED"))?;db.run("INSERT INTO save_legacy_ordinals VALUES(?,?,?,?)",&[row[0].clone(),row[1].clone(),json!(high),json!(now)])?;after=row[0].as_str().ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))?.into();}
    }
    db.run("UPDATE save_service_meta SET next_handoff_ordinal=? WHERE singleton=1",&[json!(high)])?;
    if install{db.run("INSERT INTO save_legacy_service_meta VALUES(1,1,?,?)",&[json!(hash()),json!(now)])?;}ready(db)
}
pub(crate) fn ready(db:&Sqlite)->Result<()> {
    let meta=db.query("SELECT extension_version,extension_ddl_sha256,installed_at_ms FROM save_legacy_service_meta WHERE singleton=1",&[])?;
    need(meta.len()==1&&meta[0][0]==1&&meta[0][1]==hash()&&meta[0][2].as_i64().is_some_and(|n|n>=0),"JOB_STORE_NEEDS_MIGRATION")?;
    need(db.query("PRAGMA foreign_key_check",&[])?.is_empty(),"JOB_STORE_CORRUPT")?;
    for sql in [
        "SELECT COUNT(*) FROM save_handoffs h WHERE NOT EXISTS(SELECT 1 FROM save_capture_intents i WHERE i.handoff_id=h.handoff_id) AND NOT EXISTS(SELECT 1 FROM save_legacy_ordinals l WHERE l.handoff_id=h.handoff_id)",
        "SELECT COUNT(*) FROM save_legacy_ordinals l JOIN save_handoffs h USING(handoff_id) WHERE h.principal_scope_id<>l.principal_scope_id",
        "SELECT COUNT(*) FROM save_capture_intents WHERE handoff_ordinal<=0",
        "SELECT COUNT(*) FROM save_legacy_ordinals l JOIN save_capture_intents i ON i.handoff_ordinal=l.handoff_ordinal OR i.handoff_id=l.handoff_id WHERE i.handoff_id<>l.handoff_id OR i.handoff_ordinal<>l.handoff_ordinal OR i.principal_scope_id<>l.principal_scope_id OR i.origin_kind<>'legacy_internal'",
        "SELECT COUNT(*) FROM save_capture_intents i WHERE i.origin_kind='legacy_internal' AND NOT EXISTS(SELECT 1 FROM save_legacy_ordinals l WHERE l.handoff_id=i.handoff_id AND l.principal_scope_id=i.principal_scope_id AND l.handoff_ordinal=i.handoff_ordinal)"
    ]{need(count(db,sql)?==0,"JOB_STORE_NEEDS_MIGRATION")?;}
    let high=count(db,"SELECT next_handoff_ordinal FROM save_service_meta WHERE singleton=1")?;need(high>=count(db,"SELECT COALESCE(MAX(handoff_ordinal),0) FROM save_capture_intents")?&&high>=count(db,"SELECT COALESCE(MAX(handoff_ordinal),0) FROM save_legacy_ordinals")?,"JOB_STORE_CORRUPT")
}
pub(crate) fn retention(db:&Sqlite,state:&str,owner:&Value,job:&Value)->Result<&'static str>{
    let rows=db.query("SELECT state,owner_role FROM snapshot_owners WHERE owner_id=?",&[owner.clone()])?;need(rows.len()==1&&rows[0][1]=="save_coordinator","JOB_STORE_CORRUPT")?;
    let recorded=rows[0][0].as_str().ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))?;
    if recorded=="release_pending"{return Ok("release_pending");}
    if state=="handed_off"{
        if !job.is_null(){let active=store::one(db,"SELECT COUNT(*) FROM snapshot_owners WHERE job_id=? AND owner_role='artifact_job' AND state='active'",&[job.clone()])?;if active.as_u64().is_some_and(|n|n>0){return Ok("artifact_active");}}
        return Ok(if recorded=="released"{"released"}else{"unknown"});
    }
    Ok(match recorded{"released"=>"released","unknown"=>"unknown","retain_pending"=>"capture_pending","active" if state=="artifact_retaining"=>"artifact_retaining","active"=>"capture_active",_=>return Err(Fault::new("JOB_STORE_CORRUPT"))})
}
pub(crate) fn handoff(db:&Sqlite,id:&str)->Result<Value>{
    ready(db)?;
    let rows=db.query("SELECT h.handoff_id,h.binding_id,h.owner_id,h.snapshot_json,h.state,h.artifact_request_id,h.artifact_job_id,l.handoff_ordinal,b.project_id,b.branch_id,b.principal_scope_id,o.snapshot_json,o.binding_id,o.owner_role,o.job_id FROM save_handoffs h JOIN save_legacy_ordinals l USING(handoff_id) JOIN source_bindings b ON b.binding_id=h.binding_id JOIN snapshot_owners o ON o.owner_id=h.owner_id WHERE h.handoff_id=? AND h.principal_scope_id=? AND l.principal_scope_id=h.principal_scope_id",&[json!(id),json!(store::PRINCIPAL)])?;
    need(rows.len()<=1,"JOB_STORE_CORRUPT")?;let r=rows.first().ok_or_else(||Fault::new("NOT_FOUND"))?;let snapshot=store::decoded(&r[3])?;
    need(r[10]==store::PRINCIPAL&&r[12]==r[1]&&r[13]=="save_coordinator"&&r[14].is_null()&&store::decoded(&r[11])?==snapshot&&snapshot["projectId"]==r[8]&&snapshot["branchId"]==r[9],"JOB_STORE_CORRUPT")?;
    let state=r[4].as_str().ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))?;
    let value=json!({"handoffId":r[0],"origin":"legacy_internal","originRequestId":null,"projectId":r[8],"branchId":r[9],"expectedRevision":null,"purpose":null,"label":null,"draftChoice":null,"state":state.to_ascii_uppercase(),"snapshot":snapshot,"retention":retention(db,state,&r[2],&r[6])?,"artifactRequestId":r[5],"artifactJobId":r[6],"recovery":"legacy_context_missing","cancelRequested":false,"createdOrdinal":r[7].as_i64().filter(|n|*n>0).ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))?.to_string(),"lastError":{"code":"LEGACY_CONTEXT_MISSING","messageKey":"save.LEGACY_CONTEXT_MISSING"}});
    let envelope=json!({"protocolVersion":"1.0","requestId":id,"ok":true,"data":value});crate::contracts::rpc(crate::contracts::RpcContract::Save,"save.handoff.read",true,&envelope).map_err(|_|Fault::new("JOB_STORE_CORRUPT"))?;Ok(value)
}
pub(crate) fn materialize_cancel(db:&Sqlite,id:&str)->Result<()> {
    let current=handoff(db,id)?;let rows=db.query("SELECT h.binding_id,h.owner_id FROM save_handoffs h WHERE handoff_id=?",&[json!(id)])?;need(rows.len()==1,"JOB_STORE_CORRUPT")?;let owner=&rows[0][1];
    need(store::one(db,"SELECT COUNT(*) FROM save_handoffs WHERE owner_id=? AND handoff_id<>?",&[owner.clone(),json!(id)])?==0&&store::one(db,"SELECT COUNT(*) FROM save_owner_links WHERE owner_id=? AND handoff_id<>?",&[owner.clone(),json!(id)])?==0,"HANDOFF_CONFLICT")?;
    let now=crate::artifact_store::now_ms();let handed=current["state"]=="HANDED_OFF";
    // 迁移不能把未决claim改成cancel_pending绕过H；主流程未接时保留该状态并冻结冲突。
    let claim=current["state"]=="ARTIFACT_RETAINING"||(!current["artifactJobId"].is_null()&&!handed);
    let state=if handed{"handed_off"}else if claim{current["state"].as_str().ok_or_else(||Fault::new("JOB_STORE_CORRUPT"))?}else{"cancel_pending"};
    let state=state.to_ascii_lowercase();
    db.run("INSERT INTO save_capture_intents(handoff_id,principal_scope_id,origin_kind,origin_request_id,request_hash,binding_id,planned_owner_id,project_id,branch_id,expected_revision_text,purpose,label,draft_choice_json,state,snapshot_json,current_owner_id,cancel_requested,artifact_request_id,artifact_job_id,recovery,last_error_json,handoff_ordinal,created_at_ms,updated_at_ms) VALUES(?,?,'legacy_internal',NULL,NULL,?,?,?,?,NULL,NULL,NULL,NULL,?,?,?, ?,?,?,'legacy_context_missing',NULL,?,?,?)",&[json!(id),json!(store::PRINCIPAL),rows[0][0].clone(),owner.clone(),current["projectId"].clone(),current["branchId"].clone(),json!(state),json!(store::encoded(&current["snapshot"])?),owner.clone(),json!(if handed||claim{0}else{1}),current["artifactRequestId"].clone(),current["artifactJobId"].clone(),json!(u64_string(&current["createdOrdinal"])?),json!(now),json!(now)])?;
    db.run("INSERT INTO save_owner_links VALUES(?,?,'capture')",&[json!(id),owner.clone()])
}
