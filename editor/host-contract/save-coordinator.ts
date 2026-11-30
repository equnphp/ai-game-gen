// 生产Save适配器只连接同build原生端口；超时/传输异常保留原ID与原参数，不自动重做capture。
import {invoke} from '@tauri-apps/api/core';
import {nativeHostAvailable} from './tauri';
import type {SaveCoordinatorPort,SaveRequest,SaveReply,Method,Failure} from './save-coordinator-port';
export class SaveResultUnknown extends Error {
  constructor(readonly originalRequest:SaveRequest,readonly cause:unknown){super('SAVE_RESULT_UNKNOWN');}
}
export class TauriSaveCoordinator implements SaveCoordinatorPort {
  async invoke<M extends Method>(request:SaveRequest<M>):Promise<SaveReply<M>>{
    const original=structuredClone(request);
    if(!nativeHostAvailable())return {protocolVersion:'1.0',requestId:original.requestId,ok:false,error:{code:'SESSION_REQUIRED',messageKey:'save.SESSION_REQUIRED',retryable:false,outcome:'not_submitted',handoffId:null,storeId:null,coreCode:null}} as Failure as SaveReply<M>;
    let reply:SaveReply<M>;
    try{reply=await invoke<SaveReply<M>>('save_coordinator_rpc',{request:original});}
    catch(cause){throw new SaveResultUnknown(original,cause);}
    // 详细method相关Schema在native校核；传输边界仍核原请求关联，不能接另一调用的成功回执。
    if(reply?.protocolVersion!=='1.0'||reply.requestId!==original.requestId||typeof reply.ok!=='boolean')throw new SaveResultUnknown(original,new Error('SAVE_CONTRACT_VIOLATION'));
    if(!reply.ok&&(!reply.error||!['not_submitted','submitted_unknown','known_failure'].includes(reply.error.outcome)))throw new SaveResultUnknown(original,new Error('SAVE_CONTRACT_VIOLATION'));
    return reply;
  }
}
