"""离线提取已下载的官方 ARM64 文件，输出目录可直接传给 -OpenCodeCli。

输入目录中放置以下指定版本的包，不执行安装脚本，不使用本机安装的 opencode。
https://registry.npmjs.org/opencode-linux-arm64-musl/-/opencode-linux-arm64-musl-1.17.13.tgz
https://dl-cdn.alpinelinux.org/alpine/v3.22/main/aarch64/ 下的三个 .apk 见 ALPINE。
"""
import argparse
import hashlib
import io
from pathlib import Path
import tarfile
import tempfile
import zlib

from package_inputs import CLI_FILES

NPM = "opencode-linux-arm64-musl-1.17.13.tgz"
NPM_SHA512 = (
    "3aa04687481cda6cb5aff76dcf29583694545ac736ec6e85aad6adcea24cc71e"
    "4e5619bf05d826e351358e0616b91f31d9b1ae894e2c2e5b5f6d54fa12ae84fa"
)
ALPINE = {
    "musl-1.2.5-r13.apk": ("lib/ld-musl-aarch64.so.1", "libgg_musl.so"),
    "libgcc-14.2.0-r6.apk": ("usr/lib/libgcc_s.so.1", "libgg_libgcc.so"),
    "libstdc++-14.2.0-r6.apk": ("usr/lib/libstdc++.so.6.0.33", "libgg_libstdcpp.so"),
}


def extract(archive, member, name, target):
    # Alpine v2 的签名、元信息、数据是三个连续 gzip 流。只读取数据段和指定的普通文件。
    if not archive.is_file() or archive.is_symlink() or archive.stat().st_size > 64 << 20:
        raise ValueError(f"输入包缺失或超限 {archive.name}")
    raw = archive.read_bytes()
    npm = archive.name == NPM
    if npm and hashlib.sha512(raw).hexdigest() != NPM_SHA512:
        raise ValueError("OpenCode 原包不符合锁定版本")
    for _ in range(1 if npm else 3):
        dec = zlib.decompressobj(31)
        tar = dec.decompress(raw, (256 if npm else 16) << 20)
        if not dec.eof:
            raise ValueError("归档损坏或超限")
        raw = dec.unused_data
    if raw:
        raise ValueError("归档含多余数据")
    with tarfile.open(fileobj=io.BytesIO(tar), mode="r:") as files:
        entries = [f for f in files if f.name == member]
        if len(entries) != 1 or not entries[0].isfile() or entries[0].size > len(tar):
            raise ValueError(f"归档缺失唯一文件 {member}")
        with files.extractfile(entries[0]) as src, target.open("xb") as dst:
            digest = hashlib.sha256()
            while block := src.read(1 << 20):
                digest.update(block)
                dst.write(block)
        if digest.hexdigest() != CLI_FILES[name]:
            raise ValueError(f"运行文件与 APK 输入锁不一致 {name}")


def prepare(source, output):
    if output.exists() or output.is_symlink():
        raise FileExistsError(output)
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as staging:
        ready = Path(staging) / "ready"
        binary = ready / "package/bin/opencode"
        binary.parent.mkdir(parents=True)
        extract(source / NPM, "package/bin/opencode", "libgg_oc.so", binary)
        for archive, (member, name) in ALPINE.items():
            extract(source / archive, member, name, ready / name)
        ready.rename(output)


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("source", type=Path)
    args.add_argument("output", type=Path)
    opts = args.parse_args()
    prepare(opts.source, opts.output)
