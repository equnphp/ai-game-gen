"""读取 Windows PE 和 Linux ELF 产物的机器架构。"""

from __future__ import annotations

__all__ = ["assert_desktop_machine"]

# 支持的 target -> (格式, 机器标识)
_TARGETS: dict[str, tuple[str, int]] = {
    "windows-arm64": ("pe", 0xAA64),
    "windows-x86_64": ("pe", 0x8664),
    "linux-x86_64": ("elf", 0x3E),      # EM_X86_64
    "linux-arm64": ("elf", 0xB7),       # EM_AARCH64
}

# PE/COFF 字段偏移以 PE 签名起始处为基准。
_PE_COFF_MACHINE_OFFSET = 4        # Machine @ PE + 4
_PE_SIZEOF_OPT_OFFSET = 20         # SizeOfOptionalHeader @ PE + 20（勿写成 +16/+18）
_PE_CHARACTERISTICS_OFFSET = 22    # Characteristics @ PE + 22
_PE_OPT_MAGIC_OFFSET = 24          # OptionalHeader.Magic @ PE + 24
_PE_MAGIC_PE32PLUS = 0x20B         # PE32+（64 位）
_PE_OPT_MIN_SIZE = 0x70            # PE32+ OptionalHeader 最小长度
_PE_CHARACTERISTICS_EXECUTABLE = 0x0002   # IMAGE_FILE_EXECUTABLE_IMAGE
_PE_CHARACTERISTICS_DLL = 0x2000          # IMAGE_FILE_DLL

# ELF 头部字段（ELF64 小端）
_ELF_TYPE_OFFSET = 16        # e_type
_ELF_MACHINE_OFFSET = 18     # e_machine
_ELF_VERSION_OFFSET = 20     # e_version
_ELF_EHSIZE_OFFSET = 52      # e_ehsize
_ELF_EHSIZE = 64             # ELF64 固定头大小
_ELF_ET_DYN = 3
_ELF_ET_EXEC = 2


def assert_desktop_machine(
    data: bytes,
    target: str,
    label: str,
    *,
    executable: bool = False,
) -> None:
    """校验产物二进制的机器架构与 target 匹配；不符则抛 ValueError（附 label/target）。"""
    spec = _TARGETS.get(target)
    if spec is None:
        raise ValueError(f"{label}: 未知的 target {target!r}")
    fmt, expected = spec
    if fmt == "pe":
        _assert_pe(data, target, expected, label, executable)
    else:
        _assert_elf(data, target, expected, label, executable)


def _fail(label: str, target: str, why: str) -> ValueError:
    """统一构造带 label/target 的 ValueError。"""
    return ValueError(f"{label}: 目标 {target} 产物校验失败 - {why}")


def _assert_pe(data: bytes, target: str, machine: int, label: str, executable: bool) -> None:
    """Windows PE32+ 头部校验。"""
    def err(why: str) -> ValueError:
        return _fail(label, target, why)

    if len(data) < 0x40:
        raise err("数据过短，不足以容纳 DOS 头")
    # DOS 头 MZ 标记，随后从 0x3C 取 PE 头偏移
    if data[:2] != b"MZ":
        raise err("缺少 MZ 标记")
    e_lfanew = int.from_bytes(data[0x3C:0x40], "little")
    # PE 头不能落在 DOS 头内，签名(4) + COFF(20) 至少要可读
    if e_lfanew < 0x40 or e_lfanew + 24 > len(data):
        raise err("e_lfanew 越界")
    if data[e_lfanew:e_lfanew + 4] != b"PE\x00\x00":
        raise err("缺少 PE 签名")
    pe = e_lfanew
    # 签名 + COFF(20) + OptionalHeader(SizeOfOptionalHeader) 都必须完整在界内
    sizeof_opt = int.from_bytes(data[pe + _PE_SIZEOF_OPT_OFFSET:pe + _PE_SIZEOF_OPT_OFFSET + 2], "little")
    if pe + _PE_OPT_MAGIC_OFFSET + sizeof_opt > len(data):
        raise err("COFF/OptionalHeader 越界")
    # 机器类型：ARM64=0xAA64，x64=0x8664
    actual_machine = int.from_bytes(data[pe + _PE_COFF_MACHINE_OFFSET:pe + _PE_COFF_MACHINE_OFFSET + 2], "little")
    if actual_machine != machine:
        raise err(f"machine=0x{actual_machine:04X}，期望 0x{machine:04X}")
    # PE32+ magic 与 OptionalHeader 最小长度
    if sizeof_opt < _PE_OPT_MIN_SIZE:
        raise err(f"SizeOfOptionalHeader=0x{sizeof_opt:X}，小于 0x{_PE_OPT_MIN_SIZE:X}")
    opt_magic = int.from_bytes(data[pe + _PE_OPT_MAGIC_OFFSET:pe + _PE_OPT_MAGIC_OFFSET + 2], "little")
    if opt_magic != _PE_MAGIC_PE32PLUS:
        raise err(f"OptionalHeader magic=0x{opt_magic:04X}，非 PE32+")
    # Characteristics 位域：要求 IMAGE_FILE_EXECUTABLE_IMAGE；按 executable 决定 DLL 位
    characteristics = int.from_bytes(
        data[pe + _PE_CHARACTERISTICS_OFFSET:pe + _PE_CHARACTERISTICS_OFFSET + 2], "little"
    )
    if not characteristics & _PE_CHARACTERISTICS_EXECUTABLE:
        raise err("未设置 IMAGE_FILE_EXECUTABLE_IMAGE")
    is_dll = bool(characteristics & _PE_CHARACTERISTICS_DLL)
    if is_dll != (not executable):
        raise err("DLL 标志与产物类型不符")


def _assert_elf(data: bytes, target: str, machine: int, label: str, executable: bool) -> None:
    """Linux ELF64 小端头校验。"""
    def err(why: str) -> ValueError:
        return _fail(label, target, why)

    if len(data) < _ELF_EHSIZE:
        raise err("数据过短，不足以容纳 ELF 头")
    # e_ident：魔数、64 位、小端、版本
    if data[:4] != b"\x7fELF":
        raise err("缺少 ELF 魔数")
    if data[4] != 2:      # ELFCLASS64
        raise err("非 ELF64（EI_CLASS）")
    if data[5] != 1:      # ELFDATA2LSB
        raise err("非小端（EI_DATA）")
    if data[6] != 1:      # EV_CURRENT
        raise err("EI_VERSION 非法")
    e_type = int.from_bytes(data[_ELF_TYPE_OFFSET:_ELF_TYPE_OFFSET + 2], "little")
    e_machine = int.from_bytes(data[_ELF_MACHINE_OFFSET:_ELF_MACHINE_OFFSET + 2], "little")
    e_version = int.from_bytes(data[_ELF_VERSION_OFFSET:_ELF_VERSION_OFFSET + 4], "little")
    e_ehsize = int.from_bytes(data[_ELF_EHSIZE_OFFSET:_ELF_EHSIZE_OFFSET + 2], "little")
    if e_version != 1:
        raise err("e_version 非法")
    if e_ehsize != _ELF_EHSIZE:
        raise err(f"e_ehsize={e_ehsize}，期望 {_ELF_EHSIZE}")
    if e_machine != machine:
        raise err(f"e_machine=0x{e_machine:X}，期望 0x{machine:X}")
    # 库必须 ET_DYN；可执行要求 ET_DYN 或 ET_EXEC 且入口非零
    if not executable:
        if e_type != _ELF_ET_DYN:
            raise err("库必须为 ET_DYN")
    else:
        if e_type not in (_ELF_ET_DYN, _ELF_ET_EXEC):
            raise err("可执行文件必须为 ET_DYN 或 ET_EXEC")
        if int.from_bytes(data[24:32], "little") == 0:
            raise err("可执行文件入口地址为零")
