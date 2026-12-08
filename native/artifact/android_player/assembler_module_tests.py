"""检查真实共享库的公开符号及 Android 装载布局。"""

import re
import subprocess
import sys


def run(tool, *arguments):
    result = subprocess.run([tool, *arguments], check=True, capture_output=True, text=True)
    return result.stdout


def main():
    kind, tool, module = sys.argv[1:]
    name = "gg_android_player_private_assemble_v1"
    if kind == "pe":
        output = run(tool, "-p", module)
        table = output.split("Export Table:", 1)[1]
        symbols = re.findall(r"^\s*\d+\s+0x[0-9a-fA-F]+\s+(\S+)\s*$", table, re.M)
        if symbols != [name]:
            raise ValueError(f"错误的 DLL 导出表: {symbols}")
    elif kind == "elf":
        output = run(tool, "-W", "-d", "-l", "--dyn-syms", module)
        if not re.search(r"\(SONAME\).*\[libgg_android_player_assembler\.so\]", output):
            raise ValueError("缺少指定 SONAME")
        loads = re.findall(r"^\s*LOAD\s+.*\s(0x[0-9a-fA-F]+)\s*$", output, re.M)
        if not loads or any(int(alignment, 16) != 0x4000 for alignment in loads):
            raise ValueError(f"PT_LOAD 对齐错误: {loads}")
        defined = re.findall(r"^\s*\d+:\s+\S+\s+\d+\s+\S+\s+(?:GLOBAL|WEAK)\s+DEFAULT\s+(?!UND\b)\S+\s+(\S+)\s*$", output, re.M)
        if defined != [name]:
            raise ValueError(f"错误的 ELF 导出表: {defined}")
    else:
        raise ValueError("未知的模块格式")
    print("模块导出和布局符合预期")


if __name__ == "__main__":
    main()
