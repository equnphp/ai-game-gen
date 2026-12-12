#!/usr/bin/env python3
"""从调用方给定的已封存原件生成 Android APK 开发代次；无凭据、无下载。"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import tempfile
import zipfile
import zlib

try:
    import jsonschema
except ImportError:
    jsonschema = None

RULE = 'sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046'
PROFILE = 'gg-wasm32-apk-main-touch-dev-1'
REGISTRY = 'sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec'
INSTALLATION_SCHEMA_SHA256 = 'sha256:9c528a8d9925eb5c406ad4fa84bb3b9ba301ba08139b381a5b94c023556f0c0b'
COOKER_SCHEMA_SHA256 = 'sha256:6e13921eddd21023298d966469ea2b2027a273071c7e4af800eb1f0a6b585fbf'
RESOURCES = sorted(['res/drawable/player_icon_mark.xml', 'res/mipmap-anydpi-v26/player_icon.xml',
 'res/mipmap-mdpi-v4/player_icon.png', 'res/mipmap-hdpi-v4/player_icon.png', 'res/mipmap-xhdpi-v4/player_icon.png',
 'res/mipmap-xxhdpi-v4/player_icon.png', 'res/mipmap-xxxhdpi-v4/player_icon.png'])
CORE = 'lib/arm64-v8a/libggcore.so'
ARTIFACT = 'lib/arm64-v8a/libggartifact.so'
ASSEMBLER = 'lib/arm64-v8a/libgg_android_player_assembler.so'
EDITOR = 'lib/arm64-v8a/libgamegen_editor_native.so'
PAIR = 'provenance/apk-game-runtime.pair.json'
TOUCH = 'provenance/apk-touch-host.binding.json'
INPUTS = 'provenance/apk-assembler.build-inputs.json'
COOK_BINDING = 'provenance/apk-png-cooker.binding.json'
COOK_INPUTS = 'provenance/apk-png-cooker.build-inputs.json'
JS = 'assets/game/runtime/game-runtime.js'
WASM = 'assets/game/runtime/game-runtime.wasm'
INDEX = 'assets/game/index.html'
BOOT = 'assets/game/host/apk-player-bootstrap.js'
TCORE = 'assets/game/host/apk-touch-core.js'
THOST = 'assets/game/host/apk-touch-host.js'
TEMPLATE = 'templates/apk-main-touch-game-config.template.json'
RULEFILE = 'provenance/ruleset.json'
MANIFEST = 'templates/manifest-model.json'

def fail(message):
    raise ValueError(message)

def digest(data):
    return 'sha256:' + hashlib.sha256(data).hexdigest()

def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(',', ':'), ensure_ascii=False, allow_nan=False).encode('utf-8')

def strict(raw):
    def unique(items):
        out = {}
        for key, value in items:
            if key in out: fail('JSON_DUPLICATE_KEY')
            out[key] = value
        return out
    return json.loads(raw.decode('utf-8'), object_pairs_hook=unique, parse_constant=lambda _: fail('JSON_NUMBER'))

def schema_valid(rule, value, root):
    # 仅实现冻结 Schema 实际使用的关键字；未知关键字由调用方的固定摘要阻断。
    supported = {'$schema','$id','$defs','$ref','title','description','type','const','enum',
                 'minLength','maxLength','pattern','minimum','maximum','required','properties',
                 'additionalProperties','minItems','maxItems','uniqueItems','items','contains',
                 'minContains','maxContains','allOf','anyOf','oneOf','not'}
    if not isinstance(rule,dict) or any(key not in supported for key in rule): return False
    if '$ref' in rule:
        node = root
        for part in rule['$ref'].removeprefix('#/').split('/'): node = node[part]
        return schema_valid(node,value,root)
    if 'const' in rule and rule['const'] != value: return False
    if 'enum' in rule and value not in rule['enum']: return False
    kind = rule.get('type')
    types = {'object':dict,'array':list,'string':str,'integer':int}
    if kind and (kind not in types or not isinstance(value,types[kind]) or (kind=='integer' and isinstance(value,bool))): return False
    if isinstance(value,str):
        if len(value)<rule.get('minLength',0) or len(value)>rule.get('maxLength',2**63): return False
        if 'pattern' in rule and re.search(rule['pattern'],value) is None: return False
    if isinstance(value,int) and not isinstance(value,bool):
        if value<rule.get('minimum',-2**100) or value>rule.get('maximum',2**100): return False
    if isinstance(value,dict):
        props=rule.get('properties',{})
        if any(k not in value for k in rule.get('required',[])): return False
        if rule.get('additionalProperties') is False and any(k not in props for k in value): return False
        if any(k in value and not schema_valid(r,value[k],root) for k,r in props.items()): return False
    if isinstance(value,list):
        if len(value)<rule.get('minItems',0) or len(value)>rule.get('maxItems',2**63): return False
        if rule.get('uniqueItems') and len({canonical(x) for x in value})!=len(value): return False
        if 'items' in rule and any(not schema_valid(rule['items'],x,root) for x in value): return False
        if 'contains' in rule:
            n=sum(schema_valid(rule['contains'],x,root) for x in value)
            if n<rule.get('minContains',1) or n>rule.get('maxContains',2**63): return False
    for key in ('allOf','anyOf','oneOf'):
        if key in rule:
            n=sum(schema_valid(x,value,root) for x in rule[key])
            if (key=='allOf' and n!=len(rule[key])) or (key=='anyOf' and n<1) or (key=='oneOf' and n!=1): return False
    if 'not' in rule and schema_valid(rule['not'],value,root): return False
    return True

def read_bound(record):
    if set(record) != {'source', 'sha256'}: fail('INPUT_DESCRIPTOR_INVALID')
    source = Path(record['source'])
    if not source.is_absolute() or not source.is_file() or source.is_symlink(): fail('INPUT_MISSING: ' + str(source))
    if not re.fullmatch(r'sha256:[0-9a-f]{64}', record['sha256']): fail('INPUT_HASH_INVALID')
    data = source.read_bytes()
    if digest(data) != record['sha256']: fail('INPUT_HASH_MISMATCH: ' + str(source))
    return data

def path_ok(path):
    if len(path) > 512 or not path.isascii(): return False
    for part in path.split('/'):
        if not re.fullmatch(r'[-_A-Za-z0-9](?:[-_.A-Za-z0-9]*[-_A-Za-z0-9])?', part) or len(part)>255: return False
        stem = part.split('.')[0].lower()
        if stem in ('con','prn','aux','nul') or re.fullmatch(r'(com|lpt)[0-9]', stem): return False
    return True


def dex_definitions(data):
    """只从已校验的 DEX class_defs 读取真实定义，字符串常量不算类。"""
    if (len(data) < 112 or data[:4] != b'dex\n' or data[7] != 0 or
            data[4:7] not in (b'035', b'037', b'038', b'039', b'040')):
        fail('EDITOR_DEX_INVALID')
    def u32(offset):
        if offset < 0 or offset + 4 > len(data): fail('EDITOR_DEX_INVALID')
        return struct.unpack_from('<I', data, offset)[0]
    if (u32(32) != len(data) or u32(36) != 112 or u32(40) != 0x12345678 or
            hashlib.sha1(data[32:]).digest() != data[12:32] or
            zlib.adler32(data[12:]) & 0xffffffff != u32(8)):
        fail('EDITOR_DEX_INVALID')
    def table(size_offset, offset_offset, stride):
        count, offset = u32(size_offset), u32(offset_offset)
        if (count == 0 and offset != 0) or (count and (offset < 112 or offset + count * stride > len(data))):
            fail('EDITOR_DEX_INVALID')
        return count, offset
    strings, strings_at = table(56, 60, 4)
    types, types_at = table(64, 68, 4)
    classes, classes_at = table(96, 100, 32)
    found = set()
    for index in range(classes):
        type_id = u32(classes_at + index * 32)
        if type_id >= types: fail('EDITOR_DEX_INVALID')
        string_id = u32(types_at + type_id * 4)
        if string_id >= strings: fail('EDITOR_DEX_INVALID')
        offset = u32(strings_at + string_id * 4)
        if offset < 112 or offset >= len(data): fail('EDITOR_DEX_INVALID')
        # DEX 字符串前导 ULEB128 是 UTF-16 字符数；目标描述符仅含 ASCII。
        for _ in range(5):
            if offset >= len(data): fail('EDITOR_DEX_INVALID')
            byte = data[offset]; offset += 1
            if not byte & 0x80: break
        else: fail('EDITOR_DEX_INVALID')
        end = data.find(b'\0', offset, min(len(data), offset + 65536))
        if end < 0: fail('EDITOR_DEX_INVALID')
        descriptor = data[offset:end]
        if descriptor in found: fail('EDITOR_DEX_INVALID')
        found.add(descriptor)
    return found


def native_bundle_build(bundle, core, artifact):
    # 证据中的库行既要绑定原字节，也须与设备侧相同的平台和长度口径一致。
    native_build = bundle.get('buildId', '')
    if (bundle.get('manifestVersion') != 'gg-native-runtime-bundle-2' or
            bundle.get('platform') != 'android-arm64-v8a' or
            not isinstance(native_build, str) or not re.fullmatch(r'gg-native-[0-9a-f]{64}', native_build)):
        fail('NATIVE_BUILD_INVALID')
    for data, role, name in [(core,'CORE','libggcore.so'), (artifact,'ARTIFACT','libggartifact.so')]:
        matches = [x for x in bundle.get('libraries', []) if isinstance(x, dict) and x.get('id') == role]
        if (len(matches) != 1 or matches[0].get('sha256') != digest(data) or
                matches[0].get('bytes') != str(len(data)) or matches[0].get('relativeFile') != name):
            fail('NATIVE_BUNDLE_MISMATCH')
    return native_build

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--input', type=Path, required=True, help='绝对路径：包含来源文件及预期原字节摘要的 JSON')
    p.add_argument('--schema', type=Path, required=True, help='绝对路径：冻结 installation JSON Schema')
    p.add_argument('--output', type=Path, required=True, help='不存在的输出根，包含 assets/apk-export')
    args=p.parse_args()
    if not all(x.is_absolute() for x in (args.input,args.schema,args.output)): fail('ABSOLUTE_PATH_REQUIRED')
    spec=strict(args.input.read_bytes()); schema_raw=args.schema.read_bytes()
    if digest(schema_raw)!=INSTALLATION_SCHEMA_SHA256: fail('INSTALLATION_SCHEMA_HASH_MISMATCH')
    schema=strict(schema_raw)
    cooker_schema_raw=args.schema.with_name('cooker-binding.schema.json').read_bytes()
    if digest(cooker_schema_raw)!=COOKER_SCHEMA_SHA256: fail('COOKER_SCHEMA_HASH_MISMATCH')
    cooker_schema=strict(cooker_schema_raw)
    if set(spec)!={'generation','files','compilerHeader','nativeBundle','assemblerContract','assemblerAbi','assemblerHeader','editorApk'}: fail('INPUT_FIELDS_INVALID')
    gen=spec['generation']
    if not isinstance(gen,str) or not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9_.-]{0,63}',gen) or '..' in gen: fail('GENERATION_INVALID')
    rows={}; blobs={}; folded={}
    for item in spec['files']:
        if set(item)!={'path','storage','source','sha256','provider','license'}: fail('FILE_FIELDS_INVALID')
        path=item['path']
        if not isinstance(path,str) or not path_ok(path): fail('PATH_INVALID')
        # 文件名和所有目录前缀都不能形成大小写别名或文件/目录冲突。
        parts=path.split('/')
        for i in range(len(parts)):
            prefix='/'.join(parts[:i+1]); key=prefix.lower(); directory=i<len(parts)-1
            if key in folded and (not directory or folded[key]!=(prefix,True)): fail('PATH_ALIAS')
            folded[key]=(prefix,directory)
        data=read_bound({'source':item['source'],'sha256':item['sha256']})
        if not data or len(data)>268435456: fail('FILE_SIZE_INVALID: '+path)
        if path in rows: fail('DUPLICATE_FILE')
        rows[path]={k:item[k] for k in ('path','storage','sha256','provider','license')}; rows[path]['bytes']=len(data); blobs[path]=data
    def need(path, storage=None):
        if path not in rows: fail('INPUT_MISSING: '+path)
        if storage is not None and rows[path]['storage'] != storage: fail('STORAGE_MISMATCH: '+path)
        return blobs[path]
    for path in [CORE,ARTIFACT,ASSEMBLER,EDITOR]: need(path,'native_library')
    for path in [INPUTS,COOK_BINDING,COOK_INPUTS,PAIR,JS,WASM,INDEX,BOOT,TCORE,THOST,TEMPLATE,RULEFILE,MANIFEST,'classes.dex',*RESOURCES]: need(path,'apk_asset')
    # 外部构建输入也必须提供 Android 二进制 XML，避免装入运行时组装器必然拒绝的材料。
    for path in RESOURCES:
        if path.endswith('.xml'):
            binary_xml = need(path)
            if len(binary_xml) < 8 or struct.unpack_from('<HHI', binary_xml) != (3, 8, len(binary_xml)):
                fail('PLAYER_RESOURCE_BINARY_XML_REQUIRED: ' + path)
    if digest(need(RULEFILE)) != RULE: fail('RULESET_MISMATCH')
    licenses=sorted(k for k in rows if k.startswith('assets/licenses/'))
    install_licenses=sorted(k for k in rows if k.startswith('provenance/licenses/'))
    if not licenses: fail('LICENSES_MISSING')
    for row in rows.values():
        if not isinstance(row['license'],dict) or set(row['license'])!={'id','noticePath'} or row['license']['noticePath'] not in licenses+install_licenses: fail('LICENSE_BINDING_INVALID')
    # 以已封存 APK 的实际 DEX 列表核对输入，而不是以自报路径冒充编辑器成员。
    apk=read_bound(spec['editorApk'])
    import io
    with zipfile.ZipFile(io.BytesIO(apk)) as archive:
        candidates=[n for n in archive.namelist() if re.fullmatch(r'classes[0-9]*\.dex',n)]
        dexnames=[n for n in candidates if re.fullmatch(r'classes(?:[2-9]|[1-9][0-9]+)?\.dex',n)]
        if len(candidates)!=len(dexnames): fail('EDITOR_DEX_INVALID')
        if not dexnames or len(set(dexnames))!=len(dexnames): fail('EDITOR_DEX_INVALID')
        expected_classes={b'Lcom/aimeta/gamegen/signer/AndroidApkSigner;',b'Lcom/aimeta/gamegen/signer/ApkV2Signer;'}
        observed_classes=set()
        for name in dexnames:
            expected=need('editor-code/'+name,'editor_dex')
            if archive.getinfo(name).file_size != len(expected) or archive.read(name)!=expected: fail('EDITOR_DEX_MISMATCH')
            actual_classes=dex_definitions(expected) & expected_classes
            if observed_classes & actual_classes: fail('EDITOR_DEX_DUPLICATE_CLASS')
            observed_classes.update(actual_classes)
        if observed_classes != expected_classes: fail('EDITOR_DEX_REQUIRED_CLASS_MISSING')
    dex=sorted('editor-code/'+n for n in dexnames)
    if {k for k in rows if k.startswith('editor-code/')}!=set(dex): fail('EDITOR_DEX_CLOSURE')
    pair=strict(need(PAIR)); pairhash=digest(need(PAIR))
    if pair.get('profileId')!=PROFILE or pair.get('abi')!='1.1' or not re.fullmatch(r'sha256:[0-9a-f]{64}',pair.get('profileHash','')): fail('RUNTIME_PAIR_INVALID')
    for name,path in [('game-runtime.js',JS),('game-runtime.wasm',WASM)]:
        matches=[r for r in pair.get('files',[]) if r.get('name')==name]
        if len(matches)!=1 or matches[0].get('bytes')!=len(need(path)) or 'sha256:'+matches[0].get('sha256','')!=digest(need(path)): fail('RUNTIME_PAIR_MISMATCH')
    build=pair.get('runtimeBuild','')
    if not re.fullmatch(r'gg-game-abi1\.1-[0-9a-f]{16}',build): fail('RUNTIME_BUILD_INVALID')
    input_bytes=need(INPUTS); input_json=strict(input_bytes)
    if canonical(input_json)!=input_bytes or input_json.get('schema')!='gg-apk-assembler-build-inputs/1' or input_json.get('hostPlatform')!='android-arm64': fail('ASSEMBLER_INPUT_INVALID')
    assembler_build='gg-apk-asm-1-'+digest(input_bytes)[7:]
    if assembler_build.encode() not in need(ASSEMBLER): fail('ASSEMBLER_BUILD_MISMATCH')
    contract=read_bound(spec['assemblerContract']); abi=read_bound(spec['assemblerAbi']); header=read_bound(spec['assemblerHeader'])
    headers=[x for x in input_json.get('sourceFiles',[]) if x.get('path') in ('native/artifact/android_player/package_c.h','artifact/android_player/package_c.h','src/native/artifact/android_player/package_c.h')]
    if input_json.get('contractSha256')!=digest(contract) or input_json.get('abiContractSha256')!=digest(abi) or len(headers)!=1 or headers[0].get('sha256')!=digest(header): fail('ASSEMBLER_CONTRACT_MISMATCH')
    bundle=strict(read_bound(spec['nativeBundle']))
    native_build=native_bundle_build(bundle,need(CORE),need(ARTIFACT))
    headertext=read_bound(spec['compilerHeader']).decode('utf-8')
    found=re.findall(r'gg-compiler-1-[0-9a-f]{64}',headertext)
    if len(set(found))!=1 or found[0].encode() not in need(ARTIFACT): fail('COMPILER_BUILD_MISMATCH')
    cook_bytes=need(COOK_BINDING); cook=strict(cook_bytes); ci=need(COOK_INPUTS); identity=cook.get('identity',{})
    cook_input=strict(ci)
    if (canonical(cook_input)!=ci or not schema_valid(cooker_schema['$defs']['androidBinding'],cook,cooker_schema)
        or not schema_valid(cooker_schema['$defs']['buildInputs'],cook_input,cooker_schema)):
        fail('COOKER_SCHEMA_INVALID')
    if jsonschema is not None:
        validator=jsonschema.Draft202012Validator(cooker_schema)
        validator.validate(cook)
        validator.validate(cook_input)
    # 与设备读取侧一致，来源、工具及动作的身份列表必须有稳定顺序且无重复。
    for key,field in [('sourceFiles','path'),('toolFiles','role'),('rustcActions','output'),('linkActions','output')]:
        keys=[row[field] for row in cook_input[key]]
        if keys != sorted(set(keys)): fail('COOKER_INPUT_ORDER_INVALID')
    producer=identity.get('producer',{}); cook_inputs=cook.get('buildInputs',{})
    if (canonical(cook)!=cook_bytes or cook.get('schema')!='gg-apk-png-cooker-binding/1' or cook.get('generation')!=gen
        or cook.get('cookerBuild')!=digest(canonical(identity)) or identity.get('format')!='gg-apk-png-cooker-identity/1'
        or identity.get('hostPlatform')!='android-arm64' or identity.get('mode')!='rust_static_in_editor'
        or identity.get('recipeId')!='gg-image-rgba8-1' or identity.get('variant')!='png-rgba8-whole-noresize-1'
        or identity.get('buildInputsSha256')!=digest(ci) or cook_inputs.get('path')!=COOK_INPUTS
        or cook_inputs.get('bytes')!=len(ci) or cook_inputs.get('sha256')!=digest(ci)
        or producer.get('path')!=EDITOR or producer.get('sha256')!=digest(need(EDITOR)) or producer.get('bytes')!=len(need(EDITOR))): fail('COOKER_BINDING_MISMATCH')
    def file_desc(path,mime=None):
        out={'path':path,'bytes':len(need(path)),'sha256':digest(need(path))}
        if mime: out['mime']=mime
        return out
    touch={'schema':'gg-apk-main-touch-host-binding/1','componentId':'apk-webview-offline/1','hostPlatform':'android-arm64',
      'targetRulesetHash':RULE,'runtimeProfileId':PROFILE,'runtimeProfileHash':pair['profileHash'],'runtimeBuild':build,
      'runtimePairHash':pairhash,'bridgeId':'gg-game-touch/1','bridgeVersion':1,'generation':gen,'runtimePair':file_desc(PAIR),
      'touchCore':file_desc(TCORE,'text/javascript'),'touchHost':file_desc(THOST,'text/javascript'),
      'bootstrapEntry':file_desc(INDEX,'text/html'),'bootstrapScript':file_desc(BOOT,'text/javascript'),
      'scriptOrder':['runtime/game-runtime.js','host/apk-touch-core.js','host/apk-touch-host.js','host/apk-player-bootstrap.js']}
    # 触控绑定作为原材料要求显式登记许可和预期摘要，不能由工具虚构许可。
    if need(TOUCH,'apk_asset')!=canonical(touch): fail('TOUCH_BINDING_MISMATCH')
    def signer(abi,entry):
        ds=[{'path':k,'bytes':rows[k]['bytes'],'sha256':rows[k]['sha256']} for k in dex]
        return {'abi':abi,'entry':entry,'build':digest(canonical({'abi':abi,'entry':entry,'dexFiles':ds})),'dexFiles':dex}
    roles={'sourceReader':{'modulePath':CORE,'abi':'1.0','protocol':'1.1','build':native_build},
     'gameCompiler':{'modulePath':ARTIFACT,'build':found[0],'bind':'ggapk_bind_v2','submit':'ggapk_submit_v1'},
     'assembler':{'logicalName':'apk-unsigned-assembler','abi':'gg_android_player_private/1','build':assembler_build,'modulePath':ASSEMBLER,
       'modelSchema':'gg-android-player-assembly-input/1','receiptSchema':'gg-android-player-assembly-receipt/1','contractSha256':digest(contract),'headerSha256':digest(header)},
     'cooker':{'bindingPath':COOK_BINDING,'buildInputsPath':COOK_INPUTS,'producerPath':EDITOR,'cookerBuild':cook['cookerBuild']},
     'signerAdapter':signer('gg-apk-android-signer/1','com.aimeta.gamegen.signer.AndroidApkSigner'),
     'verifier':signer('gg-apk-android-verifier/1','com.aimeta.gamegen.signer.ApkV2Signer'),
     'playerDex':{'path':'classes.dex'},'manifestModel':{'path':MANIFEST},'resourceModel':{'files':RESOURCES},'defaultIcons':{'files':RESOURCES},
     'bootstrap':{'entryPath':INDEX,'scriptPath':BOOT,'configTemplatePath':TEMPLATE},'touchHost':{'bindingPath':TOUCH,'files':[TCORE,THOST]},
     'runtimeJS':{'path':JS},'runtimeWasm':{'path':WASM},'runtimePair':{'path':PAIR},'targetRuleset':{'path':RULEFILE},
     'licenses':{'playerFiles':licenses,'installationFiles':install_licenses}}
    install={'schema':'gg-apk-offline-installation/1','componentId':'apk-webview-offline/1','hostPlatform':'android-arm64','channel':'development',
     'generation':gen,'routeId':'gg-apk-webview-main-touch.dev.1','targetRulesetHash':RULE,'acceptedSnapshotRegistries':[REGISTRY],
     'runtimeProfileId':PROFILE,'runtimeProfileHash':pair['profileHash'],'runtimeBuild':build,'runtimePairHash':pairhash,
     'roles':roles,'files':[rows[k] for k in sorted(rows)]}
    if not schema_valid(schema,install,schema): fail('INSTALLATION_SCHEMA_INVALID')
    if jsonschema is not None: jsonschema.Draft202012Validator(schema).validate(install)
    allowed={INPUTS,CORE,ARTIFACT,ASSEMBLER,EDITOR,COOK_BINDING,COOK_INPUTS,PAIR,JS,WASM,INDEX,BOOT,TCORE,THOST,TOUCH,TEMPLATE,RULEFILE,MANIFEST,'classes.dex',*RESOURCES,*dex,*licenses,*install_licenses}
    if set(rows)!=allowed: fail('UNREFERENCED_FILE_OR_MISSING')
    if args.output.exists(): fail('OUTPUT_ALREADY_EXISTS')
    args.output.parent.mkdir(parents=True,exist_ok=True)
    temp=Path(tempfile.mkdtemp(prefix='.apk-generation-',dir=args.output.parent))
    try:
        root=temp/'assets'/'apk-export'; generation=root/'generations'/gen
        generation.mkdir(parents=True)
        for path,row in rows.items():
            if row['storage']=='apk_asset':
                target=generation/'files'/path; target.parent.mkdir(parents=True,exist_ok=True); target.write_bytes(blobs[path])
        body=canonical(install); (generation/'installation.json').write_bytes(body)
        current={'schema':'gg-android-bundled-apk-export-index/1','generation':gen,'installation':{'assetPath':f'apk-export/generations/{gen}/installation.json','bytes':len(body),'sha256':digest(body)}}
        (root/'current.json').write_bytes(canonical(current))
        for path,row in rows.items():
            if row['storage']=='apk_asset' and digest((generation/'files'/path).read_bytes())!=row['sha256']: fail('READBACK_MISMATCH')
        os.rename(temp,args.output)
    finally:
        if temp.exists(): shutil.rmtree(temp)
    print(json.dumps({'output':str(args.output),'generation':gen,'installationSha256':digest(body),'rows':len(rows),'status':'materials_prepared_not_activated'},ensure_ascii=False))

if __name__=='__main__':
    try: main()
    except Exception as error:
        print('APK_GENERATION_FAILED: '+str(error),file=__import__('sys').stderr)
        raise SystemExit(2)
