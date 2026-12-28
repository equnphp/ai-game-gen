# 用固定的 ARM64 输入写出新的 debug APK，并读回签名方案、badging、Manifest 与最终 APK 内的原生库符号做身份检查。
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$NativeDir,
    [Parameter(Mandatory)] [string]$RustLibrary,
    [Parameter(Mandatory)] [string]$NdkDir,
    [Parameter(Mandatory)] [string]$AndroidSdk,
    [Parameter(Mandatory)] [string]$Gradle,
    [Parameter(Mandatory)] [string]$OutputDir,
    [string]$Python = 'python',
    [switch]$ResolveOnline,
    # APK 导出材料：build_generation.py 的输出根与同代组装器共享库；两者必须同时提供。
    [string]$ApkExportGeneration,
    [string]$ApkAssembler,
    [string]$ApkExportSchema,
    [switch]$FpsPlayer,
    [string]$OpenCodeCli,
    [string]$OpenCodeComponent,
    [string]$OpenCodeInstallationSha256
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$AndroidSdk = (Resolve-Path -LiteralPath $AndroidSdk).Path
$Gradle = (Resolve-Path -LiteralPath $Gradle).Path
$NativeDir = (Resolve-Path -LiteralPath $NativeDir).Path
$RustLibrary = (Resolve-Path -LiteralPath $RustLibrary).Path
$NdkDir = (Resolve-Path -LiteralPath $NdkDir).Path
# Gradle 实际使用 JAVA_HOME；先锁定其版本，避免不同 JDK 静默改变输出。
if (-not $env:JAVA_HOME) { throw 'Set JAVA_HOME to a JDK 17 or 21 installation.' }
$java = Join-Path $env:JAVA_HOME 'bin/java.exe'
if (-not (Test-Path -LiteralPath $java -PathType Leaf)) { throw "JDK executable missing: $java" }
$java = (Resolve-Path -LiteralPath $java).Path
$javaReport = @(& $java -version 2>&1 | ForEach-Object { "$_" })
if ($LASTEXITCODE -ne 0) { throw 'Unable to read Java version from JAVA_HOME.' }
$javaVersionLine = @($javaReport | Where-Object { $_ -match '^(openjdk|java) version ' }) | Select-Object -First 1
if (-not $javaVersionLine -or $javaVersionLine -notmatch '^(openjdk|java) version "(17|21)([.+_"-]|$)') {
    throw 'Expected JDK 17 or 21 from JAVA_HOME.'
}
$javaMajor = $Matches[2]
$javac = Join-Path $env:JAVA_HOME 'bin/javac.exe'
if (-not (Test-Path -LiteralPath $javac -PathType Leaf)) { throw "JDK compiler missing: $javac" }
$javac = (Resolve-Path -LiteralPath $javac).Path
$javacReport = @(& $javac -version 2>&1 | ForEach-Object { "$_" })
if ($LASTEXITCODE -ne 0 -or -not ($javacReport | Where-Object { $_ -match "^javac $javaMajor([.+_-]|\s|$)" })) {
    throw 'Java and javac versions from JAVA_HOME must have the same supported major version.'
}
$gradleReport = @(& $Gradle --version 2>&1 | ForEach-Object { "$_" })
if ($LASTEXITCODE -ne 0 -or -not ($gradleReport | Where-Object { $_ -match '^Gradle 8\.14\.3\s*$' })) {
    throw 'Expected Gradle 8.14.3.'
}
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

# 校验符号表中确有 defined（DEFAULT 可见性且非 UND 节索引）的 android_main、GameActivity JNI 胶水、editorBack 与 editorTextChanged 导出。
function Assert-NativeEntrySymbols {
    param([string[]]$Symbols, [string]$Label, [string]$LogPath)
    $Symbols | Select-String -Pattern ' (android_main|JNI_OnLoad|Java_com_google_androidgamesdk_GameActivity_initializeNativeCode|Java_com_aimeta_gamegen_GameGenActivity_editorBack|Java_com_aimeta_gamegen_GameGenActivity_editorTextChanged)$' |
        ForEach-Object { $_.Line } | Set-Content -LiteralPath $LogPath -Encoding utf8
    $entry = $Symbols | Select-String ' FUNC\s+GLOBAL\s+DEFAULT\s+\d+\s+android_main$'
    $gameActivity = $Symbols | Select-String ' FUNC\s+GLOBAL\s+DEFAULT\s+\d+\s+(JNI_OnLoad|Java_com_google_androidgamesdk_GameActivity_initializeNativeCode)$'
    $editorBack = $Symbols | Select-String ' FUNC\s+GLOBAL\s+DEFAULT\s+\d+\s+Java_com_aimeta_gamegen_GameGenActivity_editorBack$'
    $editorTextChanged = $Symbols | Select-String ' FUNC\s+GLOBAL\s+DEFAULT\s+\d+\s+Java_com_aimeta_gamegen_GameGenActivity_editorTextChanged$'
    if (-not $entry -or -not $gameActivity -or -not $editorBack -or -not $editorTextChanged) {
        throw "$Label lacks defined android_main, GameActivity JNI glue, GameGenActivity_editorBack, or GameGenActivity_editorTextChanged export. See $LogPath"
    }
}

if (Test-Path -LiteralPath $OutputDir) { throw "Output already exists: $OutputDir" }
$out = (New-Item -Path $OutputDir -ItemType Directory).FullName
# 仅记录执行入口及其版本；不把启动器摘要冒充完整 JDK 或 Gradle 分发包摘要。
$toolchain = [ordered]@{
    javaExecutable = $java
    javaVersion = $javaVersionLine
    javaLauncherSha256 = (Get-FileHash -LiteralPath $java -Algorithm SHA256).Hash.ToLowerInvariant()
    javacVersion = $javacReport[0]
    javacLauncherSha256 = (Get-FileHash -LiteralPath $javac -Algorithm SHA256).Hash.ToLowerInvariant()
    gradleExecutable = $Gradle
    gradleVersion = '8.14.3'
    gradleLauncherSha256 = (Get-FileHash -LiteralPath $Gradle -Algorithm SHA256).Hash.ToLowerInvariant()
    gradleJvmDetails = @($gradleReport | Where-Object { $_ -match '^(Launcher JVM|Daemon JVM|JVM):' })
    ndkVersion = '27.3.13750724'
}
$toolchain | ConvertTo-Json | Set-Content -LiteralPath "$out/toolchain-versions.json" -Encoding utf8
$stage = "$out/stage"
$gradleBuild = "$out/gradle"
$inputTool = "$PSScriptRoot/package_inputs.py"
# 未提供 APK 导出材料时沿旧路径组包（不含 APK 导出能力）；提供时由打包器核对同代清单与组装器。
$apkExport = @()
if ($ApkExportGeneration) {
    if (-not $ApkAssembler) { throw 'ApkExportGeneration requires ApkAssembler.' }
    $apkExport = @('--apk-export-generation', $ApkExportGeneration, '--apk-assembler', $ApkAssembler)
    if ($ApkExportSchema) { $apkExport += @('--apk-export-schema', $ApkExportSchema) }
}
$openCode = @()
if ($OpenCodeComponent) {
    if (-not $OpenCodeInstallationSha256) { throw 'OpenCodeComponent requires OpenCodeInstallationSha256.' }
    $openCode = @('--opencode-component', $OpenCodeComponent, '--opencode-installation-sha256', $OpenCodeInstallationSha256)
}
if ($OpenCodeCli) {
    if (-not $OpenCodeComponent) { throw 'OpenCodeCli requires bundled OpenCode worker.' }
    $openCode += @('--opencode-cli', $OpenCodeCli)
}
& $Python -B $inputTool stage --native $NativeDir --rust $RustLibrary --libcxx $libcxx --output $stage @apkExport @openCode
if ($LASTEXITCODE -ne 0) { throw "Input staging failed (exit $LASTEXITCODE)." }

# 只对启用了原生玩家入口的构建生成未签名空壳，工具链与外部编辑器共用。
$priorTemplate = $env:GG_ANDROID_FPS_TEMPLATE
$worldTemplate = "$out/world-template.apk"
$playerTemplate = "$out/fps-template.apk"
if ($FpsPlayer) {
    & $Python -B "$PSScriptRoot/fps/player/assemble.py" --template --toolchain "$out/toolchain-versions.json" --output $playerTemplate --sdk $AndroidSdk --ndk $NdkDir
    if ($LASTEXITCODE) {throw 'Failed to prepare standalone player template.'}
    # 独立应用 ID 与清单，防止用户安装探索游戏时覆盖旧靶场。
    & $Python -B "$PSScriptRoot/fps/player/assemble.py" --world-template --rust $RustLibrary --toolchain "$out/toolchain-versions.json" --output $worldTemplate --sdk $AndroidSdk --ndk $NdkDir
    if ($LASTEXITCODE) {throw 'Failed to prepare world template.'}
}
$priorWorld = $env:GG_ANDROID_WORLD_TEMPLATE
$previousSdk = $env:ANDROID_HOME
$previousStage = $env:ORG_GRADLE_PROJECT_gamegenStagedInputs
$previousBuild = $env:ORG_GRADLE_PROJECT_gamegenBuildDirectory
try {
    $env:GG_ANDROID_WORLD_TEMPLATE = if ($FpsPlayer) { $worldTemplate } else { $null }
    $env:GG_ANDROID_FPS_TEMPLATE = if ($FpsPlayer) { $playerTemplate } else { $null }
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
    $env:GG_ANDROID_WORLD_TEMPLATE = $priorWorld
    $env:GG_ANDROID_FPS_TEMPLATE = $priorTemplate
    $env:ANDROID_HOME = $previousSdk
    $env:ORG_GRADLE_PROJECT_gamegenStagedInputs = $previousStage
    $env:ORG_GRADLE_PROJECT_gamegenBuildDirectory = $previousBuild
}
$built = @(Get-ChildItem -LiteralPath "$gradleBuild/outputs/apk/debug" -Filter '*.apk' -File)
if ($built.Count -ne 1) { throw 'Expected a single arm64 debug APK.' }
$apk = $built[0].FullName
& $apksigner verify --min-sdk-version 26 --verbose --print-certs $apk *> "$out/apk-signature.log"
if ($LASTEXITCODE -ne 0) { throw 'APK debug signing verification failed.' }
# debug 签名不限制 v1/v3 等其他方案；v2 行按 Build Tools 实际输出逐字精确匹配（\r? 兼容 CRLF）。
$signatureLog = Get-Content -LiteralPath "$out/apk-signature.log" -Raw
if ($signatureLog -cnotmatch '(?m)^Verified using v2 scheme \(APK Signature Scheme v2\): true\r?$') { throw 'APK is not covered by the v2 signature scheme.' }
& $zipalign -c -P 16 -v 4 $apk *> "$out/apk-zipalign.log"
if ($LASTEXITCODE -ne 0) { throw 'APK ZIP alignment verification failed.' }
& $aapt dump badging $apk *> "$out/apk-badging.log"
if ($LASTEXITCODE -ne 0) { throw 'APK badging readback failed.' }
$badging = Get-Content -LiteralPath "$out/apk-badging.log" -Raw
foreach ($pattern in @("package: name='com\.aimeta\.gamegen'", "sdkVersion:'26'", "targetSdkVersion:'35'", "(?m)^native-code: 'arm64-v8a'\s*$",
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
# 以最终 APK 为唯一符号来源：解包一次原生库本体再验符号，避免裸暂存输入冒充成品；不再对暂存输入重复跑 readelf。
Add-Type -AssemblyName System.IO.Compression.FileSystem
$apkNativeLib = Join-Path $out 'libgamegen_editor_native.so'
$apkZip = [System.IO.Compression.ZipFile]::OpenRead($apk)
try {
    $worlds = @($apkZip.Entries | Where-Object { $_.FullName -ceq 'assets/world-template.apk' })
    if ($worlds.Count -ne [int]$FpsPlayer.IsPresent) {throw 'Unexpected world template count.'}
    if ($FpsPlayer) {
        $stream=$worlds[0].Open()
        try {$hash=(Get-FileHash -InputStream $stream -Algorithm SHA256).Hash} finally {$stream.Dispose()}
        if ($hash -ne (Get-FileHash -LiteralPath $worldTemplate).Hash) {throw 'World template mismatch.'}
    }
    $players = @($apkZip.Entries | Where-Object { $_.FullName -ceq 'assets/fps-template.apk' })
    if ($players.Count -ne [int]$FpsPlayer.IsPresent) {throw 'Unexpected player template count.'}
    if ($FpsPlayer) {
        $stream=$players[0].Open()
        try {$hash=(Get-FileHash -InputStream $stream -Algorithm SHA256).Hash} finally {$stream.Dispose()}
        if ($hash -ne (Get-FileHash -LiteralPath $playerTemplate).Hash) {throw 'Player template mismatch.'}
    }
    $nativeEntry = $apkZip.GetEntry('lib/arm64-v8a/libgamegen_editor_native.so')
    if ($null -eq $nativeEntry) { throw 'APK lacks lib/arm64-v8a/libgamegen_editor_native.so.' }
    [System.IO.Compression.ZipFileExtensions]::ExtractToFile($nativeEntry, $apkNativeLib, $true)
} finally {
    $apkZip.Dispose()
}
$apkNativeSymbols = & $readelf --wide --dyn-syms $apkNativeLib
$readelfExit = $LASTEXITCODE
# 仅清理本次输出目录内自己创建的这一份临时解包文件；符号清单按旧名 rust-entry-symbols.txt 保留供审查。
Remove-Item -LiteralPath $apkNativeLib
if ($readelfExit -ne 0) { throw "APK native library inspection failed (exit $readelfExit)." }
Assert-NativeEntrySymbols -Symbols $apkNativeSymbols -Label 'APK libgamegen_editor_native.so' -LogPath "$out/rust-entry-symbols.txt"
& $Python -B $inputTool verify --apk $apk --stage $stage > "$out/apk-receipt.json"
if ($LASTEXITCODE -ne 0) { throw 'APK library/manifest digest verification failed.' }
Write-Output $apk
