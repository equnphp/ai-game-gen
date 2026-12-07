import argparse,json,sys,unicodedata
from pathlib import Path
LANGUAGE_WHITELIST={'Godot','LayaAir','WebGL','GLB'}
BOARDS={'scene':'scene','chat':'chat','workspace':'workspace','workflow':'workflow','capture':'capture','clip':'clip','tuning':'tuning','evidence':'evidence','templates':'templates','imports':'imports','publish':'publish'}
p=argparse.ArgumentParser();p.add_argument('directory');p.add_argument('--strict-keys',default='');a=p.parse_args();root=Path(a.directory)
def fail(items):
 for x in items:print('｜'.join(map(str,x)))
 sys.exit(1)
if not root.is_dir():fail([root,'-','not a directory'])
strict=set(filter(None,a.strict_keys.split(',')));problems=[]
for path in sorted(root.glob('*.json')):
 raw=path.read_bytes();name=path.name
 if raw.startswith(b'\xef\xbb\xbf'):problems.append((name,'-','UTF-8 BOM'))
 try:
  def hook(pairs):
   keys=[k for k,_ in pairs]
   if len(keys)!=len(set(keys)):raise ValueError('duplicate keys')
   return dict(pairs)
  data=json.loads(raw.decode('utf-8'),object_pairs_hook=hook)
 except Exception as e:problems.append((name,'-',f'JSON parse: {e}'));continue
 if not isinstance(data,dict):problems.append((name,'-','root must be object'));continue
 # 画板文件按去掉 .json 的画板 id 查名单；补充文件按去掉 _ui.json 的画板 id 检查前缀。
 base=name.removesuffix('_ui.json');ui=name.endswith('_ui.json');prefix=base if (ui or base in BOARDS.values()) else None
 if name in strict:prefix=base
 for key,value in data.items():
  if isinstance(value,list) and len(value)==7 and all(isinstance(v,str) for v in value):
   for index,text in enumerate(value):
    clean=text
    for word in LANGUAGE_WHITELIST:clean=clean.replace(word,'')
    allowed={0:{'latin'},1:{'han'},2:{'han'},3:{'han','hiragana','katakana'},4:{'hangul'},5:{'latin'},6:{'latin'}}[index]
    for char in clean:
     script=None;label=unicodedata.name(char,'UNKNOWN')
     if label.startswith('CJK UNIFIED IDEOGRAPH-'):script='han'
     elif label.startswith('HIRAGANA '):script='hiragana'
     elif label.startswith('KATAKANA '):script='katakana'
     elif label.startswith('HANGUL '):script='hangul'
     if script and script not in allowed:problems.append((name,key,f'language {index} unexpected {script} character {char}'))
  if not isinstance(value,list) or len(value)!=7 or any(not isinstance(v,str) or not v.strip() for v in value):problems.append((name,key,'value must be 7 non-empty strings'))
  if prefix and not key.startswith(prefix+'.'):problems.append((name,key,f'key must start with {prefix}.'))
if problems:
 for x in problems:print('｜'.join(x))
 sys.exit(1)
files=len(list(root.glob('*.json')));print(f'locales ok: {files} 文件；严格前缀名单 {len(BOARDS)} 个；strict 扩展 {len(strict)} 个')
