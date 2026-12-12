"""核验冻结 Bun ZIP 和成员，并输出可复验的 ELF 静态观察。"""

import argparse
import hashlib
import io
import json
from pathlib import Path
import struct
from zipfile import BadZipFile, ZipFile


# 固定材料来自 android-opencode-service-install.1/materials.json 和
# android-opencode-offline-session.1/android-runtime-candidate.1.json。
ZIP_BYTES = 48_952_305
ZIP_SHA256 = "587471d26c8cc685debc5655cd5bf6d95d052a3b4a4956bdc922f8c6f1779396"
MEMBER = "bun-linux-aarch64-android/bun"
MEMBER_BYTES = 112_897_128
MEMBER_SHA256 = "1a0f8ebfc8c348bc3b9b00b515fd2247f9974dcf21b4337fbcd214fef595864e"

ELF_HEADER = struct.Struct("<16sHHIQQQIHHHHHH")
PROGRAM_HEADER = struct.Struct("<IIQQQQQQ")
DYNAMIC_ENTRY = struct.Struct("<qQ")
NOTE_HEADER = struct.Struct("<III")
PT_LOAD, PT_DYNAMIC, PT_INTERP, PT_NOTE = 1, 2, 3, 4
DT_NULL, DT_NEEDED, DT_STRTAB, DT_STRSZ = 0, 1, 5, 10
DT_FLAGS_1, DF_1_PIE = 0x6FFFFFFB, 0x08000000


def verified_bytes(stream, size, expected, label):
    """对将被解析的同一份原字节核对长度和 SHA-256。"""
    data = stream.read(size + 1)
    if len(data) != size:
        raise ValueError(f"{label} 字节数不符（预期 {size}）")
    sha256 = hashlib.sha256(data).hexdigest()
    if sha256 != expected:
        raise ValueError(f"{label} SHA-256 不符（实际 {sha256}）")
    return data, {"bytes": len(data), "sha256": f"sha256:{sha256}"}


def range_end(offset, size, limit, label):
    if offset > limit or size > limit - offset:
        raise ValueError(f"{label} 越界")
    return offset + size


def single_segment(programs, kind, label):
    hits = [p for p in programs if p[0] == kind]
    if len(hits) != 1 or hits[0][5] == 0:
        raise ValueError(f"{label} 缺失、为空或不唯一")
    return hits[0]


def mapped_offset(loads, address, size):
    # 动态表使用虚拟地址，只能从一个实际有文件字节的 LOAD 段映射。
    hits = [
        p[2] + address - p[3]
        for _, p in loads
        if address >= p[3] and address - p[3] + size <= p[5]
    ]
    if len(hits) != 1:
        raise ValueError("ELF 动态地址无法唯一映射到文件")
    return hits[0]


def dynamic_facts(data, programs, loads):
    _, _, offset, address, _, size, _, _ = single_segment(programs, PT_DYNAMIC, "PT_DYNAMIC")
    if size % DYNAMIC_ENTRY.size or mapped_offset(loads, address, size) != offset:
        raise ValueError("PT_DYNAMIC 的文件范围与 LOAD 不一致")
    needed_offsets = []
    fields = {}
    for pos in range(offset, offset + size, DYNAMIC_ENTRY.size):
        tag, value = DYNAMIC_ENTRY.unpack_from(data, pos)
        if tag == DT_NULL:
            break
        if tag == DT_NEEDED:
            needed_offsets.append(value)
        elif tag in (DT_STRTAB, DT_STRSZ, DT_FLAGS_1):
            if tag in fields:
                raise ValueError("ELF 动态表标记重复")
            fields[tag] = value
    else:
        raise ValueError("ELF 动态表缺少 DT_NULL")

    size = fields.get(DT_STRSZ, 0)
    if DT_STRTAB not in fields or not size:
        raise ValueError("ELF 动态字符串表缺失")
    start = mapped_offset(loads, fields[DT_STRTAB], size)
    needed = []
    for value in needed_offsets:
        if value >= size:
            raise ValueError("DT_NEEDED 名称索引越界")
        end = data.find(b"\0", start + value, start + size)
        if end <= start + value:
            raise ValueError("DT_NEEDED 名称为空或未终止")
        needed.append(data[start + value:end].decode("ascii"))
    flags = fields.get(DT_FLAGS_1)
    return {
        "dtNeeded": needed,
        "dtFlags1": hex(flags) if flags is not None else None,
        "df1Pie": flags is not None and bool(flags & DF_1_PIE),
    }


def android_ident(data, programs):
    # Android build note 描述构建目标 API；设备最低可用 API 需要另行实测。
    identities = []
    for kind, _, offset, _, _, size, _, _ in programs:
        if kind != PT_NOTE:
            continue
        limit = offset + size
        while offset < limit:
            pos = range_end(offset, NOTE_HEADER.size, limit, "ELF note 头")
            name_size, desc_size, note_type = NOTE_HEADER.unpack_from(data, offset)
            desc = range_end(pos, (name_size + 3) & ~3, limit, "ELF note 名称")
            offset = range_end(desc, (desc_size + 3) & ~3, limit, "ELF note 描述")
            if note_type != 1 or data[pos:pos + name_size] != b"Android\0":
                continue
            if desc_size != 132:
                raise ValueError("Android ident note 长度不符")
            api, ndk, build = struct.unpack_from("<I64s64s", data, desc)
            identities.append({
                "apiLevel": api,
                "ndkVersion": ndk.split(b"\0", 1)[0].decode("ascii"),
                "ndkBuild": build.split(b"\0", 1)[0].decode("ascii"),
            })
    if len(identities) != 1:
        raise ValueError("Android ident note 缺失或不唯一")
    return identities[0]


def elf_facts(data):
    if len(data) < ELF_HEADER.size:
        raise ValueError("ELF 文件头不完整")
    ident, kind, machine, version, entry, phoff, _, _, ehsize, phsize, phnum, *_ = (
        ELF_HEADER.unpack_from(data)
    )
    if (ident[:7] != b"\x7fELF\x02\x01\x01" or version != 1
            or machine != 183 or kind != 3 or ehsize != ELF_HEADER.size):
        raise ValueError("预期 ELF64 little-endian AArch64 ET_DYN")
    if phoff < ehsize or phsize != PROGRAM_HEADER.size or not 0 < phnum < 0xFFFF:
        raise ValueError("ELF 程序头表形状不符")
    end = range_end(phoff, phsize * phnum, len(data), "ELF 程序头表")
    programs = [PROGRAM_HEADER.unpack_from(data, pos) for pos in range(phoff, end, phsize)]

    loads = []
    load_facts = []
    for index, program in enumerate(programs):
        ptype, flags, offset, vaddr, _, file_size, mem_size, align = program
        if file_size:
            range_end(offset, file_size, len(data), "ELF 段")
        if ptype != PT_LOAD:
            continue
        if file_size > mem_size or (align > 1 and (
                align & (align - 1) or offset % align != vaddr % align)):
            raise ValueError("PT_LOAD 尺寸或对齐无效")
        loads.append((index, program))
        load_facts.append({
            "programHeaderIndex": index,
            "offset": hex(offset),
            "virtualAddress": hex(vaddr),
            "fileBytes": file_size,
            "memoryBytes": mem_size,
            "flags": flags,
            "alignment": hex(align),
        })
    if not loads:
        raise ValueError("ELF 缺少 PT_LOAD")
    interp = single_segment(programs, PT_INTERP, "PT_INTERP")
    raw_path = data[interp[2]:interp[2] + interp[5]]
    if not raw_path.startswith(b"/") or not raw_path.endswith(b"\0") or b"\0" in raw_path[:-1]:
        raise ValueError("PT_INTERP 字符串无效")
    return {
        "class": "ELF64",
        "endianness": "little",
        "machine": "AArch64",
        "machineCode": machine,
        "type": "ET_DYN",
        "typeCode": kind,
        "entryPoint": hex(entry),
        "interpreter": raw_path[:-1].decode("ascii"),
        "loadSegments": load_facts,
        "androidIdent": android_ident(data, programs),
        **dynamic_facts(data, programs, loads),
    }


def observe(archive_path):
    with archive_path.open("rb") as stream:
        raw_zip, archive_identity = verified_bytes(stream, ZIP_BYTES, ZIP_SHA256, "Bun ZIP")
    # 从已核 ZIP 内读取唯一成员，不把同目录中的独立 ELF 当作输入。
    with ZipFile(io.BytesIO(raw_zip)) as archive:
        matches = [member for member in archive.infolist() if member.filename == MEMBER]
        if len(matches) != 1 or matches[0].file_size != MEMBER_BYTES:
            raise ValueError("Bun ZIP 成员缺失、重复或声明字节数不符")
        with archive.open(matches[0]) as stream:
            member, member_identity = verified_bytes(stream, MEMBER_BYTES, MEMBER_SHA256, "Bun ELF")
    return {
        "kind": "bun-android-arm64-elf-static-observation",
        "sourceArchive": archive_identity,
        "archiveMember": {"name": MEMBER, **member_identity},
        "elf": elf_facts(member),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="冻结的 Bun Android ARM64 ZIP")
    parser.add_argument("--output", required=True, type=Path, help="新的观察 JSON 文件")
    args = parser.parse_args()
    try:
        observation = observe(args.archive)
        payload = (json.dumps(observation, ensure_ascii=False, indent=2, sort_keys=True) + "\n")
        # 独占创建，防止覆盖输入原件、此前的观察或其他文件。
        with args.output.open("xb") as output:
            output.write(payload.encode("utf-8"))
    except (OSError, ValueError, BadZipFile) as exc:
        parser.exit(1, f"静态观察失败：{exc}\n")


if __name__ == "__main__":
    main()
