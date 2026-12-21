# 从当前 checkout 构建 Release 原生输入，再生成 SDK 开发签名的 ARM64 APK。
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$AndroidSdk,
    [Parameter(Mandatory)] [string]$NdkDir,
    [Parameter(Mandatory)] [string]$CMake,
    [Parameter(Mandatory)] [string]$Ninja,
    [Parameter(Mandatory)] [string]$CatalogTool,
    [Parameter(Mandatory)] [string]$Cargo,
    [Parameter(Mandatory)] [string]$Python,
    [Parameter(Mandatory)] [string]$Gradle,
    [Parameter(Mandatory)] [string]$OutputDir,
    [ValidateRange(1, 256)] [int]$Jobs = 6,
    [switch]$ResolveOnline,
    # 可选：APK 导出安装代次输出根（base APK 先行构建后，由 build_generation.py 生成）与同代组装器共享库。
    [string]$ApkExportGeneration,
    [string]$ApkAssembler,
    [string]$ApkExportSchema,
    # 指向 JoltPhysics 5.4.0 源码根；未指定时保留原有的轻量作者构建。
    [string]$FpsJoltRoot,
    [string]$OpenCodeComponent,
    [string]$OpenCodeInstallationSha256,
    # 记录 rustc 与链接命令行，供同代 cooker 构建输入生成器解析。
    [switch]$CargoVerbose,
    # 经包装器调用 NDK clang，把最终共享库的真实链接参数记入 <输出根>/rust-link-actions.jsonl。
    [switch]$CaptureLinkActions
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$AndroidSdk = (Resolve-Path -LiteralPath $AndroidSdk).Path
$NdkDir = (Resolve-Path -LiteralPath $NdkDir).Path
$CMake = (Resolve-Path -LiteralPath $CMake).Path
$Ninja = (Resolve-Path -LiteralPath $Ninja).Path
$CatalogTool = (Resolve-Path -LiteralPath $CatalogTool).Path
$Cargo = (Resolve-Path -LiteralPath $Cargo).Path
$Python = (Resolve-Path -LiteralPath $Python).Path
$Gradle = (Resolve-Path -LiteralPath $Gradle).Path
$repo = (Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path
$ndkBin = "$NdkDir/toolchains/llvm/prebuilt/windows-x86_64/bin"
$ndkToolchain = "$NdkDir/build/cmake/android.toolchain.cmake"
$rustc = Join-Path (Split-Path -Parent $Cargo) 'rustc.exe'
foreach ($file in @($ndkToolchain, "$ndkBin/clang.exe", "$ndkBin/clang++.exe", "$ndkBin/llvm-ar.exe", $rustc,
                     "$AndroidSdk/platforms/android-36/android.jar", "$AndroidSdk/build-tools/36.0.0/apksigner.bat")) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "Required build input missing: $file" }
}
if (-not (Get-Content -LiteralPath "$NdkDir/source.properties" | Select-String '^Pkg.Revision\s*=\s*27\.3\.13750724\s*$')) {
    throw 'Expected NDK r27d (27.3.13750724).'
}
if (Test-Path -LiteralPath $OutputDir) { throw "Output already exists: $OutputDir" }
$out = (New-Item -ItemType Directory -Path $OutputDir).FullName
$nativeBuild = "$out/native"
$rustBuild = "$out/rust"
$rustTarget = 'aarch64-linux-android'
$clangTarget = "${rustTarget}26"
$cargoManifest = "$repo/editor-native/Cargo.toml"
$cargoLock = "$repo/editor-native/Cargo.lock"
$lockHash = (Get-FileHash -LiteralPath $cargoLock).Hash.ToLowerInvariant()

# Cargo 的链接器和依赖里的 C/C++ 编译统一使用同一 NDK 与 API 级别。
$toolEnv = [ordered]@{
    RUSTUP_TOOLCHAIN = '1.100.0'
    RUSTC = $rustc
    CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = "$ndkBin/clang.exe"
    CARGO_ENCODED_RUSTFLAGS = [string]::Join([char]31, @(
        '-C', "link-arg=--target=$clangTarget", '-C', 'link-arg=-Wl,-z,max-page-size=16384'))
    CC_aarch64_linux_android = "$ndkBin/clang.exe"
    CXX_aarch64_linux_android = "$ndkBin/clang++.exe"
    AR_aarch64_linux_android = "$ndkBin/llvm-ar.exe"
    CFLAGS_aarch64_linux_android = "--target=$clangTarget -D__BIONIC_NO_PAGE_SIZE_MACRO"
    CXXFLAGS_aarch64_linux_android = "--target=$clangTarget -D__BIONIC_NO_PAGE_SIZE_MACRO"
    ANDROID_NDK_HOME = $NdkDir
    ANDROID_NDK_ROOT = $NdkDir
}
if ($CaptureLinkActions) {
    # 包装器只记录 argv 后原样转交 NDK clang；响应文件内容在记录时展开。
    $linkLog = "$out/rust-link-actions.jsonl"
    $shim = "$out/link-wrapper.cmd"
    $lines = @(
        '@echo off',
        ('"{0}" "{1}" "{2}" "{3}" %*' -f $Python, "$repo/editor-native/android/link_wrapper.py", $linkLog, "$ndkBin/clang.exe"),
        'exit /b %ERRORLEVEL%'
    )
    $lines | Set-Content -LiteralPath $shim -Encoding ascii
    $toolEnv['CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER'] = $shim
}
$toolEnv["GG_ANDROID_FPS_PHYSICS"] = $null
$toolEnv["GG_ANDROID_FPS_CORE"] = $null
$priorEnv = @{}
try {
    foreach ($entry in $toolEnv.GetEnumerator()) {
        $priorEnv[$entry.Key] = [Environment]::GetEnvironmentVariable($entry.Key, 'Process')
        [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
    }
    $version = & $rustc --version
    if ($LASTEXITCODE -ne 0 -or $version -notmatch '^rustc 1\.100\.0\s') { throw 'Expected Rust 1.100.0 from Rustup.' }
    $cargoVersion = & $Cargo --version
    if ($LASTEXITCODE -ne 0 -or $cargoVersion -notmatch '^cargo 1\.100\.0\s') { throw 'Expected Cargo 1.100.0 from Rustup.' }
    $version, $cargoVersion | Set-Content -LiteralPath "$out/rust-toolchain.log" -Encoding utf8

    # CMake 会把工具路径写入原生身份 JSON，Windows 路径统一使用正斜杠。
    $configure = @(
        '-S', "$repo/native", '-B', $nativeBuild, '-G', 'Ninja',
        '-DCMAKE_BUILD_TYPE=Release', "-DCMAKE_MAKE_PROGRAM=$Ninja",
        "-DCMAKE_TOOLCHAIN_FILE=$ndkToolchain", '-DANDROID_ABI=arm64-v8a',
        '-DANDROID_PLATFORM=android-26', '-DANDROID_STL=c++_shared',
        '-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON', "-DGG_CATALOG_IDENTITY_TOOL=$CatalogTool",
        "-DPython3_EXECUTABLE=$Python") | ForEach-Object { $_.Replace('\', '/') }
    & $CMake @configure *> "$out/cmake-configure.log"
    if ($LASTEXITCODE -ne 0) { throw "CMake configure failed. See $out/cmake-configure.log" }
    & $CMake --build $nativeBuild --target gg_native_inventory --parallel $Jobs *> "$out/cmake-build.log"
    if ($LASTEXITCODE -ne 0) { throw "Native inventory build failed. See $out/cmake-build.log" }

    if ($FpsJoltRoot) {
        $physics="$out/jolt-fps"
        $jolt=(Resolve-Path -LiteralPath $FpsJoltRoot).Path.Replace("\","/")
        $options=@("-S","$repo/editor-native/android/fps","-B",$physics,"-G","Ninja","-DCMAKE_BUILD_TYPE=Release",
            "-DCMAKE_MAKE_PROGRAM=$Ninja","-DCMAKE_TOOLCHAIN_FILE=$ndkToolchain","-DANDROID_ABI=arm64-v8a",
            "-DANDROID_PLATFORM=android-26","-DANDROID_STL=c++_shared","-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON",
            "-DGG_JOLT_ROOT=$jolt") | ForEach-Object { $_.Replace("\","/") }
        & $CMake @options *> "$out/fps-configure.log"
        if ($LASTEXITCODE) {throw "FPS configure failed"}
        & $CMake --build $physics --target gg_fps_physics --parallel $Jobs *> "$out/fps-build.log"
        if ($LASTEXITCODE) {throw "FPS build failed"}
        $env:GG_ANDROID_FPS_PHYSICS=$physics
        $env:GG_ANDROID_FPS_CORE=$nativeBuild
    }
    $cargoArgs = @('build', '--manifest-path', $cargoManifest, '--lib', '--target', $rustTarget,
                    '--target-dir', $rustBuild, '--release', '--locked', '--jobs', $Jobs)
    if (-not $ResolveOnline) { $cargoArgs += '--offline' }
    if ($CargoVerbose) { $cargoArgs += '-vv' }
    & $Cargo @cargoArgs *> "$out/cargo-build.log"
    if ($LASTEXITCODE -ne 0) { throw "Rust library build failed. See $out/cargo-build.log" }
} finally {
    foreach ($entry in $priorEnv.GetEnumerator()) {
        [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
    }
}

if ((Get-FileHash -LiteralPath $cargoLock).Hash.ToLowerInvariant() -cne $lockHash) {
    throw 'Cargo.lock changed during build.'
}
$rustLib = "$rustBuild/$rustTarget/release/libgamegen_editor_native.so"
$packageArgs = @{
    NativeDir = $nativeBuild
    FpsPlayer = [bool]$FpsJoltRoot
    RustLibrary = $rustLib
    NdkDir = $NdkDir
    AndroidSdk = $AndroidSdk
    Gradle = $Gradle
    Python = $Python
    OutputDir = "$out/package"
    ResolveOnline = $ResolveOnline
}
if ($ApkExportGeneration) {
    $packageArgs.ApkExportGeneration = $ApkExportGeneration
    $packageArgs.ApkAssembler = $ApkAssembler
    if ($ApkExportSchema) { $packageArgs.ApkExportSchema = $ApkExportSchema }
}
if ($OpenCodeComponent) {
    if (-not $OpenCodeInstallationSha256) { throw 'OpenCodeComponent requires OpenCodeInstallationSha256.' }
    $packageArgs.OpenCodeComponent = $OpenCodeComponent
    $packageArgs.OpenCodeInstallationSha256 = $OpenCodeInstallationSha256
}
$apk = & "$PSScriptRoot/assemble-debug.ps1" @packageArgs
$receipt = [ordered]@{
    cargoLockSha256 = $lockHash
    rustProfile = 'release'
    linkActionsLog = if ($CaptureLinkActions) { 'rust-link-actions.jsonl' } else { $null }
    nativeProfile = 'Release'
    rustTarget = $rustTarget
    ndkVersion = '27.3.13750724'
    apiLevel = 26
    elfPageBytes = 16384
    apkReceipt = 'package/apk-receipt.json'
}
$receipt | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$out/source-build-receipt.json" -Encoding utf8
Write-Output $apk
