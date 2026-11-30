// 只从native拥有的UUID目录验证ready与完整manifest闭包；DB中的任意相对路径不构成文件授权。
use crate::{store_io::{directory_lease,open_read_bound},wire::*};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{collections::BTreeMap,fs::File,io::{Read,Seek,SeekFrom},path::Path,sync::{Arc,Mutex}};
fn digest(bytes:&[u8])->String{format!("sha256:{:x}",Sha256::digest(bytes))}
fn hash(value:&Value)->Result<&str>{let s=value.as_str().ok_or_else(||Fault::new("ARTIFACT_INTEGRITY_ERROR"))?;need(s.len()==71&&s.starts_with("sha256:")&&s[7..].bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)),"ARTIFACT_INTEGRITY_ERROR")?;Ok(s)}
fn io<T>(value:std::io::Result<T>)->Result<T>{value.map_err(|_|Fault::new("ARTIFACT_INTEGRITY_ERROR"))}
fn small(file:&mut File,maximum:usize)->Result<Vec<u8>>{let size=io(file.metadata())?.len();need(size<=maximum as u64,"LIMIT_EXCEEDED")?;let mut bytes=Vec::with_capacity(size as usize);io(file.read_to_end(&mut bytes))?;need(bytes.len() as u64==size,"ARTIFACT_INTEGRITY_ERROR")?;Ok(bytes)}
pub(crate) struct ArtifactBlock {pub hash:String,pub bytes:u64,pub purpose:String,file:Mutex<File>}
impl ArtifactBlock {
    pub fn read(&self,offset:u64,maximum:usize)->Result<Value>{
        need(offset<=self.bytes&&maximum>0&&maximum<=1048576,"RANGE_INVALID")?;
        let amount=(self.bytes-offset).min(maximum as u64) as usize;let mut bytes=vec![0;amount];let mut file=self.file.lock().map_err(|_|Fault::new("ARTIFACT_INTEGRITY_ERROR"))?;
        io(file.seek(SeekFrom::Start(offset)))?;io(file.read_exact(&mut bytes))?;let mut output=blob(&bytes);output["offset"]=json!(offset.to_string());output["eof"]=json!(offset+amount as u64==self.bytes);Ok(output)
    }
}
pub(crate) struct ArtifactFiles {pub reference:Value,pub manifest:Value,pub blocks:BTreeMap<String,Arc<ArtifactBlock>>,pub root_hash:String,_root:File,_directory:File,_block_directory:File,_ready:File}
impl ArtifactFiles {
    pub fn open(root:&Path,reference:&Value,options:&Value,snapshot:&Value)->Result<Arc<Self>>{
        let artifact=string(reference,"artifactId")?;need(uuid(artifact)&&reference["kind"]=="runtime_bundle","ARTIFACT_INTEGRITY_ERROR")?;
        let total_expected=u64_string(&reference["bytes"])?;need(total_expected<=536870912,"LIMIT_EXCEEDED")?;
        let root_lease=directory_lease(root)?;let directory=root.join(artifact);let directory_lease=directory_lease(&directory)?;let block_directory=crate::store_io::directory_lease(&directory.join("blocks"))?;
        let mut ready=open_read_bound(&directory.join("ready.json"))?;let marker=parse(&small(&mut ready,65536)?,65536)?;shape(&marker,&["manifestHash","format"])?;
        let root_hash=hash(&reference["manifestHash"])?;need(marker["format"]=="gg-artifact-ready-1"&&marker["manifestHash"]==root_hash&&reference["contentHash"]==root_hash,"ARTIFACT_INTEGRITY_ERROR")?;
        let mut root_file=open_read_bound(&directory.join("manifest.json"))?;let raw=small(&mut root_file,8388608)?;need(digest(&raw)==root_hash,"ARTIFACT_INTEGRITY_ERROR")?;
        let manifest=parse(&raw,8388608)?;crate::contracts::check(crate::contracts::Contract::RuntimeBundle,&manifest).map_err(|_|Fault::new("ARTIFACT_INTEGRITY_ERROR"))?;
        need(manifest["bundleFormat"]=="gg-runtime-bundle-1"&&manifest["schemaCatalogHash"]==snapshot["schemaCatalogHash"],"ARTIFACT_INTEGRITY_ERROR")?;
        for key in ["entrySceneId","runtimeProfileId","runtimeProfileHash","catalogHash","compilerBuild"]{need(manifest[key]==options[key],"ARTIFACT_INTEGRITY_ERROR")?;}
        let mut total=raw.len() as u64;let mut blocks=BTreeMap::new();
        blocks.insert(root_hash.into(),Arc::new(ArtifactBlock{hash:root_hash.into(),bytes:raw.len() as u64,purpose:"root_manifest".into(),file:Mutex::new(root_file)}));
        let declared=manifest["blocks"].as_array().filter(|a|a.len()<=4096).ok_or_else(||Fault::new("ARTIFACT_INTEGRITY_ERROR"))?;
        for item in declared{
            let h=hash(&item["hash"])?;let bytes=u64_string(&item["bytes"])?;need(bytes<=67108864&&!blocks.contains_key(h),"ARTIFACT_INTEGRITY_ERROR")?;
            let mut file=open_read_bound(&directory.join("blocks").join(&h[7..]))?;need(io(file.metadata())?.len()==bytes,"ARTIFACT_INTEGRITY_ERROR")?;
            let mut actual=Sha256::new();let mut buffer=vec![0;1048576];let mut count=0u64;loop{let n=io(file.read(&mut buffer))?;if n==0{break;}actual.update(&buffer[..n]);count+=n as u64;need(count<=bytes,"ARTIFACT_INTEGRITY_ERROR")?;}
            need(count==bytes&&format!("sha256:{:x}",actual.finalize())==h,"ARTIFACT_INTEGRITY_ERROR")?;
            total=total.checked_add(bytes).filter(|n|*n<=total_expected).ok_or_else(||Fault::new("ARTIFACT_INTEGRITY_ERROR"))?;
            blocks.insert(h.into(),Arc::new(ArtifactBlock{hash:h.into(),bytes,purpose:string(item,"purpose")?.into(),file:Mutex::new(file)}));
        }
        need(total==total_expected,"ARTIFACT_INTEGRITY_ERROR")?;
        Ok(Arc::new(Self{reference:reference.clone(),manifest,blocks,root_hash:root_hash.into(),_root:root_lease,_directory:directory_lease,_block_directory:block_directory,_ready:ready}))
    }
    pub fn projection(&self)->Value{
        let blocks:Vec<Value>=self.blocks.values().filter(|b|b.hash!=self.root_hash).map(|b|json!({"hash":b.hash,"bytes":b.bytes.to_string(),"purpose":b.purpose})).collect();let root=&self.blocks[&self.root_hash];
        json!({"artifact":self.reference,"format":self.manifest["bundleFormat"],"contentVerified":true,"blocks":blocks,"manifestIndex":[],"pageComplete":true,"rootManifest":{"hash":self.root_hash,"bytes":root.bytes.to_string()}})
    }
}
