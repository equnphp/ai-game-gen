# 用固定的 ARM64 输入写出新的 debug APK，并读回签名、Manifest 和原生字节。
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$NativeDir,
    [Parameter(Mandatory)] [string]$RustLibrary,
    [Parameter(Mandatory)] [string]$NdkDir,
    [Parameter(Mandatory)] [string]$AndroidSdk,
    [Parameter(Mandatory)] [string]$Gradle,
    [Parameter(Mandatory)] [string]$OutputDir,
    [string]$Python = 'python',
    [switch]$ResolveOnline
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$AndroidSdk = (Resolve-Path -LiteralPath $AndroidSdk).Path
$Gradle = (Resolve-Path -LiteralPath $Gradle).Path
$NativeDir = (Resolve-Path -LiteralPath $NativeDir).Path
$RustLibrary = (Resolve-Path -LiteralPath $RustLibrary).Path
$NdkDir = (Resolve-Path -LiteralPath $NdkDir).Path
$ndkRevision = Get-Content -LiteralPath "$NdkDir/source.properties" |
    Select-String '^Pkg.Revision\s*=\s*27\.3\.13750724\s*$'
if (-not $ndkRevision) { throw 'Expected NDK r27d (27.3.13750724).' }
$libcxx = "$NdkDir/toolchains/llvm/prebuilt/windows-x86_64/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so"
$apksigner = "$AndroidSdk/build-tools/36.0.0/apksigner.bat"
$aapt = "$AndroidSdk/build-tools/36.0.0/aapt.exe"
$zipalign = "$AndroidSdk/build-tools/36.0.0/zipalign.exe"
$readelf = "$NdkDir/toolchains/llvm/prebuilt/windows-x86_64/bin/llvm-readelf.exe"
foreach ($file in @($libcxx, $apksigner, $aapt, $zipalign, $readelf, "$AndroidSdk/platforms/android-36/android.jar")) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "Build input missing: $file" }
}
if (Test-Path -LiteralPath $OutputDir) { throw "Output already exists: $OutputDir" }
$out = (New-Item -Path $OutputDir -ItemType Directory).FullName
$stage = "$out/stage"
$gradleBuild = "$out/gradle"
$inputTool = "$PSScriptRoot/package_inputs.py"
& $Python -B $inputTool stage --native $NativeDir --rust $RustLibrary --libcxx $libcxx --output $stage
if ($LASTEXITCODE -ne 0) { throw "Input staging failed (exit $LASTEXITCODE)." }

# 记录 Rust 入口及 GameActivity 的 JNI 导出，并确认它们确实由选定共享库提供。
$rustSymbols = & $readelf --wide --dyn-syms "$stage/jniLibs/arm64-v8a/libgamegen_editor_native.so"
if ($LASTEXITCODE -ne 0) { throw "Rust shared library inspection failed (exit $LASTEXITCODE)." }
$symbolLog = "$out/rust-entry-symbols.txt"
$rustSymbols | Select-String -Pattern ' (android_main|JNI_OnLoad|Java_com_google_androidgamesdk_GameActivity_initializeNativeCode)$' |
    ForEach-Object { $_.Line } | Set-Content -LiteralPath $symbolLog -Encoding utf8
$entry = $rustSymbols | Select-String ' FUNC\s+GLOBAL\s+DEFAULT\s+\d+\s+android_main$'
$gameActivity = $rustSymbols | Select-String ' FUNC\s+GLOBAL\s+DEFAULT\s+\d+\s+(JNI_OnLoad|Java_com_google_androidgamesdk_GameActivity_initializeNativeCode)$'
if (-not $entry -or -not $gameActivity) { throw "Rust cdylib lacks an exported Android entry or GameActivity JNI glue. See $symbolLog" }

$previousSdk = $env:ANDROID_HOME
$previousStage = $env:ORG_GRADLE_PROJECT_gamegenStagedInputs
$previousBuild = $env:ORG_GRADLE_PROJECT_gamegenBuildDirectory
try {
    $env:ANDROID_HOME = $AndroidSdk
    # 通过 Gradle 项目属性环境变量交付路径，避免 gradle.bat 重新拆分带空格的路径。
    $env:ORG_GRADLE_PROJECT_gamegenStagedInputs = $stage
    $env:ORG_GRADLE_PROJECT_gamegenBuildDirectory = $gradleBuild
    $gradleArgs = @('-p', $PSScriptRoot, '--project-cache-dir', "$out/gradle-project-cache", '--console', 'plain', '--no-daemon')
    if (-not $ResolveOnline) { $gradleArgs += '--offline' }
    $gradleArgs += 'assembleDebug'
    & $Gradle @gradleArgs *> "$out/gradle-build.log"
    if ($LASTEXITCODE -ne 0) { throw "Gradle assembleDebug failed (exit $LASTEXITCODE). See $out/gradle-build.log" }
} finally {
    $env:ANDROID_HOME = $previousSdk
    $env:ORG_GRADLE_PROJECT_gamegenStagedInputs = $previousStage
    $env:ORG_GRADLE_PROJECT_gamegenBuildDirectory = $previousBuild
}
$built = @(Get-ChildItem -LiteralPath "$gradleBuild/outputs/apk/debug" -Filter '*.apk' -File)
if ($built.Count -ne 1) { throw 'Expected a single arm64 debug APK.' }
$apk = $built[0].FullName
& $apksigner verify --min-sdk-version 26 --verbose --print-certs $apk *> "$out/apk-signature.log"
if ($LASTEXITCODE -ne 0) { throw 'APK debug signing verification failed.' }
& $zipalign -c -P 16 -v 4 $apk *> "$out/apk-zipalign.log"
if ($LASTEXITCODE -ne 0) { throw 'APK ZIP alignment verification failed.' }
& $aapt dump badging $apk *> "$out/apk-badging.log"
if ($LASTEXITCODE -ne 0) { throw 'APK badging readback failed.' }
$badging = Get-Content -LiteralPath "$out/apk-badging.log" -Raw
foreach ($pattern in @("package: name='com\.aimeta\.gamegen'", "sdkVersion:'26'", "(?m)^native-code: 'arm64-v8a'\s*$",
                       "launchable-activity: name='com\.aimeta\.gamegen\.GameGenActivity'")) {
    if ($badging -cnotmatch $pattern) { throw "APK declaration differs from $pattern" }
}
& $aapt dump xmltree $apk AndroidManifest.xml *> "$out/apk-manifest.log"
if ($LASTEXITCODE -ne 0) { throw 'APK Manifest readback failed.' }
$manifest = Get-Content -LiteralPath "$out/apk-manifest.log" -Raw
if ($manifest -cnotmatch 'android:extractNativeLibs[^\r\n]*=\(type 0x12\)0xffffffff' -or
    $manifest -cnotmatch 'android\.app\.lib_name[^\r\n]*\r?\n[^\r\n]*"gamegen_editor_native"') {
    throw 'APK Manifest native extraction or GameActivity library declaration differs.'
}
& $Python -B $inputTool verify --apk $apk --stage $stage > "$out/apk-receipt.json"
if ($LASTEXITCODE -ne 0) { throw 'APK library/manifest digest verification failed.' }
Write-Output $apk
