// 仅编译本程序内置合同；关闭外部引用，不以作者文件或网络内容注册校验器。
use crate::wire::*;
use serde_json::{json,Value};
use std::{collections::HashMap,sync::{Arc,Mutex,OnceLock}};
type Compiled=std::result::Result<jsonschema::Validator,()>;
struct NoExternalSchema;
impl jsonschema::Retrieve for NoExternalSchema {
    fn retrieve(&self,_uri:&jsonschema::Uri<String>)->std::result::Result<Value,Box<dyn std::error::Error+Send+Sync>>{
        // 即使未来Cargo特性被其他依赖合并打开，也不能变成任意文件或网络解析器。
        Err("External schema retrieval is disabled".into())
    }
}
pub(crate) enum Contract {Artifact,CompilerMetadata,CompilerInputs,CompilerPort,RuntimeBundle,PluginVerifierPin,PluginVerifierComponent,PluginVerifierInputs}
#[derive(Clone,Copy)]pub(crate) enum RpcContract {Artifact,Save,Recovery}
pub(crate) fn check(kind:Contract,value:&Value)->Result<()> {
    static ARTIFACT:OnceLock<Compiled>=OnceLock::new();static METADATA:OnceLock<Compiled>=OnceLock::new();
    static RUNTIME_BUNDLE:OnceLock<Compiled>=OnceLock::new();
    static INPUTS:OnceLock<Compiled>=OnceLock::new();static PORT:OnceLock<Compiled>=OnceLock::new();
    // 核验器的分发清单与编译器组件的安装身份独立。
    static VERIFIER_PIN:OnceLock<Compiled>=OnceLock::new();
    static VERIFIER_COMPONENT:OnceLock<Compiled>=OnceLock::new();
    static VERIFIER_INPUTS:OnceLock<Compiled>=OnceLock::new();
    let (slot,bytes)=match kind {
        Contract::RuntimeBundle=>(&RUNTIME_BUNDLE,include_str!("../../../../native/engine/runtime_bundle.schema.json")),
        Contract::Artifact=>(&ARTIFACT,include_str!("artifact/contracts/artifact-port.schema.json")),
        Contract::CompilerMetadata=>(&METADATA,include_str!("compiler/contracts/compiler-component.schema.json")),
        Contract::CompilerInputs=>(&INPUTS,include_str!("compiler/contracts/compiler-build-inputs.schema.json")),
        Contract::CompilerPort=>(&PORT,include_str!("compiler/contracts/compiler-component-port.schema.json")),
        Contract::PluginVerifierPin=>(&VERIFIER_PIN,include_str!("plugin/contracts/plugin-verifier-install-pin.schema.json")),
        Contract::PluginVerifierComponent=>(&VERIFIER_COMPONENT,include_str!("plugin/contracts/plugin-verifier-component.schema.json")),
        Contract::PluginVerifierInputs=>(&VERIFIER_INPUTS,include_str!("../../../plugin-verifier/contracts/build-inputs.schema.json")),
    };
    let validator=slot.get_or_init(||{
        let schema:Value=serde_json::from_str(bytes).map_err(|_|())?;
        // 关闭网络/文件解析的依赖特性；合同自身无外部$ref，未知引用使构建校验器失败。
        jsonschema::draft202012::options().with_retriever(NoExternalSchema).should_validate_formats(true).build(&schema).map_err(|_|())
    }).as_ref().map_err(|_|Fault::new("INTERNAL_ERROR"))?;
    need(validator.is_valid(value),"INVALID_MESSAGE")
}
pub(crate) fn rpc(kind:RpcContract,method:&str,response:bool,value:&Value)->Result<()> {
    // method由原始请求/耐久记录关联；不能让别的方法的成功data混过整个消息union。
    static CACHE:OnceLock<Mutex<HashMap<String,std::result::Result<Arc<jsonschema::Validator>,()>>>>=OnceLock::new();
    static ARTIFACT:OnceLock<Value>=OnceLock::new();static SAVE:OnceLock<Value>=OnceLock::new();static SAVE_INDEX:OnceLock<Value>=OnceLock::new();
    static RECOVERY:OnceLock<Value>=OnceLock::new();static RECOVERY_INDEX:OnceLock<Value>=OnceLock::new();
    let (name,root,pointer)=match kind {
        RpcContract::Artifact=>{
            let root=ARTIFACT.get_or_init(||serde_json::from_str(include_str!("artifact/contracts/artifact-port.schema.json")).expect("内置Artifact合同必须是合法JSON"));
            let branches=root["oneOf"].as_array().ok_or_else(||Fault::new("INTERNAL_ERROR"))?;
            let index=branches.iter().take(12).position(|b|b["properties"]["method"]["const"]==method).ok_or_else(||Fault::new("UNSUPPORTED_METHOD"))?;
            ("artifact",root,format!("/oneOf/{}",if response {if value["ok"]==true {index+12}else{24}}else{index}))
        },
        RpcContract::Recovery=>{
            let root=RECOVERY.get_or_init(||serde_json::from_str(include_str!("artifact/contracts/artifact-recovery-port.schema.json")).expect("内置Recovery合同必须是合法JSON"));
            let index=RECOVERY_INDEX.get_or_init(||serde_json::from_str(include_str!("artifact/contracts/recovery-method-index.json")).expect("内置Recovery索引必须是合法JSON"));
            let method=index["methods"].as_array().and_then(|a|a.iter().find(|m|m["method"]==method)).ok_or_else(||Fault::new("UNSUPPORTED_METHOD"))?;
            let key=if response{if value["ok"]==true{"successPointer"}else{"failurePointer"}}else{"requestPointer"};
            ("recovery",root,string(method,key)?.strip_prefix('#').ok_or_else(||Fault::new("INTERNAL_ERROR"))?.to_owned())
        },
        RpcContract::Save=>{
            let root=SAVE.get_or_init(||serde_json::from_str(include_str!("save/contracts/save-coordinator-port.schema.json")).expect("内置Save合同必须是合法JSON"));
            let index=SAVE_INDEX.get_or_init(||serde_json::from_str(include_str!("save/contracts/method-index.json")).expect("内置方法索引必须是合法JSON"));
            let method=index["methods"].as_array().and_then(|a|a.iter().find(|m|m["method"]==method)).ok_or_else(||Fault::new("UNSUPPORTED_METHOD"))?;
            let key=if response {if value["ok"]==true {"successPointer"}else{"failurePointer"}}else{"requestPointer"};
            ("save",root,string(method,key)?.strip_prefix('#').ok_or_else(||Fault::new("INTERNAL_ERROR"))?.to_owned())
        }
    };
    let key=format!("{name}:{pointer}");
    let validator={let mut cache=CACHE.get_or_init(||Mutex::new(HashMap::new())).lock().map_err(|_|Fault::new("INTERNAL_ERROR"))?;
        cache.entry(key).or_insert_with(||{
            let mut selected=root.pointer(&pointer).ok_or(())?.clone();
            if let Some(definitions)=root.get("$defs"){selected["$defs"]=definitions.clone();}
            selected["$schema"]=json!("https://json-schema.org/draft/2020-12/schema");
            jsonschema::draft202012::options().with_retriever(NoExternalSchema).should_validate_formats(true).build(&selected).map(Arc::new).map_err(|_|())
        }).clone().map_err(|_|Fault::new("INTERNAL_ERROR"))?
    };
    need(validator.is_valid(value),if response{"NATIVE_CONTRACT_VIOLATION"}else{"INVALID_MESSAGE"})
}
