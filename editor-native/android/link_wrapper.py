"""记录链接器的真实调用参数后原样转交给 NDK clang。

cargo 把本脚本（经 link-wrapper.cmd）设为目标链接器。每次调用把 argv 追加为一行 JSON 数组；
rustc 在 Windows 上可能用 @响应文件传递长参数，这里展开响应文件内容一并记录，
让“最终 .so 的链接动作”可被事后复算。它只是调用记录，不是封闭沙箱采集。
"""
import json
import sys


def split_response(text: str) -> list:
    """按 Windows 命令行规则拆分响应文件：双引号成对，反斜杠仅在引号前有转义含义。"""
    items, current, quoted, argument = [], [], False, False
    index = 0
    while index < len(text):
        char = text[index]
        if char == "\\":
            run = 0
            while index < len(text) and text[index] == "\\":
                run += 1
                index += 1
            if index < len(text) and text[index] == '"':
                current.append("\\" * (run // 2))
                if run % 2:
                    current.append('"')
                else:
                    quoted = not quoted
                argument = True
            else:
                current.append("\\" * run)
            continue
        if char == '"':
            quoted = not quoted
            argument = True
        elif char in " \t\r\n" and not quoted:
            if argument:
                items.append("".join(current))
                current, argument = [], False
        else:
            current.append(char)
            argument = True
        index += 1
    if argument:
        items.append("".join(current))
    return items


def expand(argv: list) -> list:
    expanded = []
    for item in argv:
        if item.startswith("@") and len(item) > 1:
            try:
                with open(item[1:], encoding="utf-8", errors="strict") as response:
                    expanded.extend(split_response(response.read()))
                continue
            except OSError:
                pass
        expanded.append(item)
    return expanded


def main() -> int:
    if len(sys.argv) < 3:
        sys.stderr.write("usage: link_wrapper.py <log.jsonl> <linker> [args...]\n")
        return 2
    log, linker = sys.argv[1], sys.argv[2]
    argv = sys.argv[3:]
    with open(log, "a", encoding="utf-8") as sink:
        sink.write(json.dumps([linker] + expand(argv), ensure_ascii=False) + "\n")
    # 不能用 subprocess 的列表重排参数：逐字转交，保持 rustc 生成的引号与转义。
    import subprocess
    command = [linker] + argv
    return subprocess.call(command)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except OSError as failure:
        sys.stderr.write(f"link wrapper failed: {failure}\n")
        sys.exit(1)
