# egui 编辑器开发便携包

使用 Python 3.10+ 的标准库。运行目标平台的 Cargo release 构建和原生 CMake 构建后，将实际产物交给组装脚本。

| 目标键 | 编辑器 Rust target | 原生清单 platform |
|---|---|---|
| `windows-arm64` | `aarch64-pc-windows-msvc` | `windows-arm64` |
| `linux-x86_64` | `x86_64-unknown-linux-gnu` | `linux-x64` |
| `linux-arm64` | `aarch64-unknown-linux-gnu` | `linux-arm64` |

```text
python -B editor-native/packaging/package_desktop.py --target linux-x86_64 --editor <gamegen-editor-native> --native <CMake构建目录> --out <输出根>
```

Windows 传入 `gamegen-editor-native.exe`，并用 `--windows-runtime <目录>` 指定同目标 LLVM-MinGW 发布物的 `libc++.dll` 和 `libunwind.dll` 所在目录。Linux 使用目标系统的图形和 C++ 运行库。

脚本校核编辑器、原生三库与随包 Windows 运行库的文件头，以及原生三库对构建清单的 SHA-256 和长度。成功后输出 `<输出根>/<目标键>/`，其中 `GameGen.exe` 或 `GameGen` 与 `native/<目标键>/` 同级。启动时保留此目录结构。已有目标目录时，请指定新的输出根。
