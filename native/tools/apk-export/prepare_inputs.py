#!/usr/bin/env python3
"""从显式提供的同次构建材料准备安装代次输入；不推断许可或补造材料。"""
import argparse
import hashlib
import json
import re
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SCHEMA = ROOT / 'native/contracts/apk/android-apk-editor-export.1/apk-offline-installation.android-main-touch.schema.json'
ABI = ROOT / 'native/contracts/apk/android-apk-assembler-private-abi.1/abi-v1.json'
CONTRACT = ABI.with_name('assembler-contract.schema.json')
HEADER = ROOT / 'native/artifact/android_player/package_c.h'
CORE = ROOT / 'native/artifact/h5/touch-host.template/touch-host.core.js'


def fail(message):
    raise ValueError(message)


def file_path(path):
    if not path.is_absolute() or not path.is_file() or path.is_symlink():
        fail('INPUT_MISSING_OR_NOT_ABSOLUTE: ' + str(path))
    return path


def directory(path):
    if not path.is_absolute() or not path.is_dir() or path.is_symlink():
        fail('INPUT_DIRECTORY_MISSING_OR_NOT_ABSOLUTE: ' + str(path))
    return path


def sha(path):
    h = hashlib.sha256()
    with file_path(path).open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            h.update(chunk)
    return 'sha256:' + h.hexdigest()


def descriptor(path):
    return {'source': str(path), 'sha256': sha(path)}


def parse_json(path):
    # 重复键不能让来源或许可在不同读取器间产生不同解释。
    def unique(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                fail('JSON_DUPLICATE_KEY: ' + key)
            result[key] = value
        return result
    with file_path(path).open('r', encoding='utf-8') as stream:
        return json.load(stream, object_pairs_hook=unique,
                         parse_constant=lambda _: fail('JSON_NUMBER_INVALID'))


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=(
        '--licenses 指向 UTF-8 JSON：{"files":{"逻辑路径":{"provider":"来源ID",'
        '"license":{"id":"许可ID","noticePath":"许可逻辑路径"}}},'
        '"notices":{"assets/licenses/文件名":"原件绝对路径"}}；'
        'files 必须逐项覆盖包括许可文件和 editor-code/classes*.dex 在内的实际闭包。'))
    for name in ('base-apk', 'native-dir', 'assembler-so', 'assembler-build-inputs', 'rust-lib',
                 'wasm-pair-dir', 'touch-template-dir', 'player-shell-dir', 'cooker-binding',
                 'cooker-build-inputs', 'touch-binding', 'ruleset', 'licenses', 'output'):
        parser.add_argument('--' + name, type=Path, required=True)
    parser.add_argument('--generation', required=True)
    parser.add_argument('--generation-output', type=Path,
                        help='生成的安装代次根目录；默认位于 input.json 同目录，名称为 <文件名>-generation')
    parser.add_argument('--schema', type=Path, default=SCHEMA)
    parser.add_argument('--touch-core', type=Path, default=CORE)
    parser.add_argument('--compiler-header', type=Path)
    parser.add_argument('--dry-run', action='store_true', help='只准备 input.json 与从 APK 提取的实际 DEX')
    args = parser.parse_args()
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9_.-]{0,63}', args.generation) or '..' in args.generation:
        fail('GENERATION_INVALID')
    # 先检查明确提供的全部入口，再创建任何输出，缺失证据必须关闭生成。
    for name in ('base_apk', 'assembler_so', 'assembler_build_inputs', 'rust_lib',
                 'cooker_binding', 'cooker_build_inputs', 'touch_binding', 'ruleset', 'licenses'):
        file_path(getattr(args, name))
    for name in ('native_dir', 'wasm_pair_dir', 'touch_template_dir', 'player_shell_dir'):
        directory(getattr(args, name))
    for path in (args.schema, args.touch_core, ABI, CONTRACT, HEADER):
        file_path(path)
    if not args.output.is_absolute() or args.output.exists() or not args.output.parent.is_dir():
        fail('INPUT_OUTPUT_INVALID: ' + str(args.output))
    generation_output = args.generation_output or args.output.with_name(args.output.stem + '-generation')
    if not generation_output.is_absolute() or generation_output.exists():
        fail('GENERATION_OUTPUT_INVALID: ' + str(generation_output))
    dex_dir = args.output.with_name(args.output.name + '.dex')
    if dex_dir.exists():
        fail('DEX_OUTPUT_EXISTS: ' + str(dex_dir))

    entries = {}
    def add(logical, storage, path):
        if logical in entries:
            fail('DUPLICATE_LOGICAL_PATH: ' + logical)
        entries[logical] = (storage, file_path(path))

    for lib in ('libggcore.so', 'libggartifact.so'):
        add('lib/arm64-v8a/' + lib, 'native_library', args.native_dir / lib)
    add('lib/arm64-v8a/libgg_android_player_assembler.so', 'native_library', args.assembler_so)
    add('lib/arm64-v8a/libgamegen_editor_native.so', 'native_library', args.rust_lib)
    for name, path in [('apk-assembler.build-inputs.json', args.assembler_build_inputs),
                       ('apk-png-cooker.binding.json', args.cooker_binding),
                       ('apk-png-cooker.build-inputs.json', args.cooker_build_inputs),
                       ('apk-touch-host.binding.json', args.touch_binding), ('ruleset.json', args.ruleset)]:
        add('provenance/' + name, 'apk_asset', path)
    add('provenance/apk-game-runtime.pair.json', 'apk_asset', args.wasm_pair_dir / 'game-runtime.pair.json')
    for name in ('game-runtime.js', 'game-runtime.wasm'):
        add('assets/game/runtime/' + name, 'apk_asset', args.wasm_pair_dir / name)
    for source, target in [('index.template.html', 'assets/game/index.html'),
                           ('apk-touch-host.js', 'assets/game/host/apk-touch-host.js'),
                           ('apk-player-bootstrap.js', 'assets/game/host/apk-player-bootstrap.js'),
                           ('apk-main-touch-game-config.template.json', 'templates/apk-main-touch-game-config.template.json')]:
        add(target, 'apk_asset', args.touch_template_dir / source)
    add('assets/game/host/apk-touch-core.js', 'apk_asset', args.touch_core)
    add('classes.dex', 'apk_asset', args.player_shell_dir / 'classes.dex')
    add('templates/manifest-model.json', 'apk_asset', args.player_shell_dir / 'manifest-model.json')
    # 安装代次使用同次 AAPT2 编译产物，resource-model 里的 XML 是给壳工具重编的源文件。
    compiled = parse_json(args.player_shell_dir / 'shell-receipt.json').get('compiledResources')
    player_resources = {
        'res/drawable/player_icon_mark.xml', 'res/mipmap-anydpi-v26/player_icon.xml',
        *(f'res/mipmap-{size}-v4/player_icon.png' for size in ('mdpi', 'hdpi', 'xhdpi', 'xxhdpi', 'xxxhdpi')),
    }
    if not isinstance(compiled, dict) or set(compiled) != player_resources:
        fail('PLAYER_SHELL_COMPILED_RESOURCES_REQUIRED: rerun prepare-shell')
    for logical in sorted(player_resources):
        path = file_path(args.player_shell_dir / 'apk-resources' / logical)
        if compiled[logical] != {'bytes': path.stat().st_size, 'sha256': sha(path)}:
            fail('PLAYER_SHELL_RESOURCE_HASH_MISMATCH: ' + logical)
        add(logical, 'apk_asset', path)

    # 许可清单必须逐逻辑文件给来源及许可；notice 原件同样显式提供，不能默认归属。
    licenses = parse_json(args.licenses)
    if not isinstance(licenses, dict) or set(licenses) != {'files', 'notices'}:
        fail('LICENSE_MANIFEST_INVALID')
    metadata = licenses['files']
    if not isinstance(metadata, dict) or not isinstance(licenses['notices'], dict):
        fail('LICENSE_MANIFEST_INVALID')
    for logical, source in licenses['notices'].items():
        if not isinstance(logical, str) or not logical.startswith(('assets/licenses/', 'provenance/licenses/')) or not isinstance(source, str):
            fail('LICENSE_NOTICE_INVALID')
        add(logical, 'apk_asset', Path(source))
    if not any(p.startswith('assets/licenses/') for p in licenses['notices']):
        fail('PLAYER_LICENSES_MISSING')

    compiler_header = args.compiler_header or args.native_dir / 'generated/compiler-build.hpp'
    common = {'compilerHeader': descriptor(compiler_header),
              'nativeBundle': descriptor(args.native_dir / 'native-runtime-bundle.json'),
              'assemblerContract': descriptor(CONTRACT), 'assemblerAbi': descriptor(ABI),
              'assemblerHeader': descriptor(HEADER), 'editorApk': descriptor(args.base_apk)}
    created = []
    own_dex_dir = False
    own_output = False
    try:
        # DEX 必须来自本次实际 base APK，重复的 ZIP 成员和异常名称均拒绝。
        dex_members = []
        with zipfile.ZipFile(args.base_apk) as apk:
            candidates = [i for i in apk.infolist() if re.fullmatch(r'classes[0-9]*\.dex', i.filename)]
            names = [i.filename for i in candidates]
            if (not names or len(set(names)) != len(names) or 'classes.dex' not in names or
                    any(not re.fullmatch(r'classes(?:[2-9]|[1-9][0-9]+)?\.dex', n) for n in names)):
                fail('EDITOR_DEX_INVALID')
            if any(i.file_size <= 0 or i.file_size > 268435456 for i in candidates):
                fail('EDITOR_DEX_SIZE_INVALID')
            dex_dir.mkdir()
            own_dex_dir = True
            for member in candidates:
                target = dex_dir / member.filename
                member_hash = hashlib.sha256()
                with apk.open(member) as src, target.open('xb') as dst:
                    created.append(target)
                    while True:
                        data = src.read(1024 * 1024)
                        if not data:
                            break
                        member_hash.update(data)
                        dst.write(data)
                if target.stat().st_size != member.file_size:
                    fail('EDITOR_DEX_SIZE_MISMATCH')
                extracted_hash = sha(target)
                if extracted_hash != 'sha256:' + member_hash.hexdigest():
                    fail('EDITOR_DEX_READBACK_MISMATCH: ' + member.filename)
                dex_members.append({'name': member.filename, 'bytes': member.file_size,
                                    'sha256': extracted_hash})
                add('editor-code/' + member.filename, 'editor_dex', target)
        if sha(args.base_apk) != common['editorApk']['sha256']:
            fail('EDITOR_APK_CHANGED_DURING_READ')
        if set(metadata) != set(entries):
            fail('LICENSE_CLOSURE_MISMATCH: missing=' + repr(sorted(set(entries) - set(metadata))) +
                 ' extra=' + repr(sorted(set(metadata) - set(entries))))
        rows = []
        for logical in sorted(entries):
            item = metadata[logical]
            if (not isinstance(item, dict) or set(item) != {'provider', 'license'} or
                    not isinstance(item['provider'], str) or not item['provider'] or
                    not isinstance(item['license'], dict) or set(item['license']) != {'id', 'noticePath'} or
                    not isinstance(item['license']['id'], str) or not item['license']['id'] or
                    item['license']['noticePath'] not in licenses['notices']):
                fail('LICENSE_METADATA_INVALID: ' + logical)
            storage, path = entries[logical]
            rows.append({'path': logical, 'storage': storage, **descriptor(path), **item})
        # 将每次重新提取的来源和已读回成员一并留证；该文件不进入 APK 材料清单。
        if sha(args.base_apk) != common['editorApk']['sha256']:
            fail('EDITOR_APK_CHANGED_DURING_READ')
        origin = {'schema': 'gg-apk-editor-dex-origin/1', 'editorApk': common['editorApk'],
                  'members': sorted(dex_members, key=lambda member: member['name'])}
        origin_path = dex_dir / 'source-manifest.json'
        with origin_path.open('xb') as stream:
            created.append(origin_path)
            stream.write(json.dumps(origin, ensure_ascii=False, sort_keys=True,
                                    separators=(',', ':'), allow_nan=False).encode('utf-8'))
        spec = {'generation': args.generation, 'files': rows, **common}
        data = json.dumps(spec, ensure_ascii=False, sort_keys=True, separators=(',', ':'), allow_nan=False).encode('utf-8')
        with args.output.open('xb') as stream:
            own_output = True
            stream.write(data)
    except BaseException:
        if own_output:
            args.output.unlink(missing_ok=True)
        for path in created:
            path.unlink(missing_ok=True)
        if own_dex_dir:
            dex_dir.rmdir()
        raise
    if args.dry_run:
        print('prepared_input_not_validated: ' + str(args.output))
        return 0
    return subprocess.run([sys.executable, str(Path(__file__).with_name('build_generation.py')),
                           '--input', str(args.output), '--schema', str(args.schema),
                           '--output', str(generation_output)], check=False).returncode


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, TypeError, zipfile.BadZipFile) as exc:
        print(str(exc), file=sys.stderr)
        sys.exit(2)
