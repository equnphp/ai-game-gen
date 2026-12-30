package com.aimeta.gamegen;

import android.content.Intent;
import android.graphics.Color;
import android.os.Bundle;
import android.view.KeyEvent;
import android.view.KeyCharacterMap;
import android.view.View;
import java.util.HashSet;
import androidx.activity.OnBackPressedCallback;
import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.core.view.WindowInsetsControllerCompat;

import com.google.androidgamesdk.GameActivity;
import com.google.androidgamesdk.EditorInputActions;
import com.google.androidgamesdk.gametextinput.State;

// 使用锁定版本的原生 Activity 生命周期。Rust 负责编辑器入口和 Core 加载。
public final class GameGenActivity extends GameActivity {
    private final AssetDocuments docs = new AssetDocuments(this);
    private final ApkDocumentWriter apkDocuments = new ApkDocumentWriter(this);
    private static native void editorBack();
    private static native void editorTextChanged();
    private final EditorTextInput textInput = new EditorTextInput(this);

    @Override
    protected InputEnabledSurfaceView createSurfaceView() {
        InputEnabledSurfaceView surface = new InputEnabledSurfaceView(this) {
            @Override public boolean dispatchKeyEventPreIme(KeyEvent event) {
                // 系统转发虚拟键盘上的直接文本按键时，输入法可能截获部分按下而只送达抬键。
                // 硬件键盘、真正的软键盘和组合输入始终走原有通道。
                return routeTextKey(event) || super.dispatchKeyEventPreIme(event);
            }
        };
        EditorInputActions.install(this, surface);
        return surface;
    }

    // 即使后台期间没有渲染帧，也要把这次暂停交给原生固定步循环。
    private static native void gamePaused();

    @Override
    protected void onPause() {
        textKeys.clear();
        gamePaused();
        super.onPause();
    }

    private final HashSet<Integer> textKeys = new HashSet<>();

    private boolean routeTextKey(KeyEvent event) {
        // 与按下配对的抬键同样消费，避免光标与第二条输入通道重复处理。
        if (event.getDeviceId() != KeyCharacterMap.VIRTUAL_KEYBOARD) return false;
        int key = event.getKeyCode();
        if (event.getAction() == KeyEvent.ACTION_UP && textKeys.remove(key)) return true;
        if (event.getAction() == KeyEvent.ACTION_DOWN
                && (event.getFlags() & KeyEvent.FLAG_SOFT_KEYBOARD) == 0
                && !event.isCtrlPressed() && !event.isAltPressed() && !event.isMetaPressed()) {
            int code = event.getUnicodeChar();
            if (code > 0 && Character.isValidCodePoint(code) && !Character.isISOControl(code)
                    && textInput.commitHardwareKey(code)) {
                textKeys.add(key);
                return true;
            }
        }
        return false;
    }

    private Integer previousOrientation;

    // 仅试玩持有横屏，退回编辑器时恢复原来的方向策略。
    public String previewOrientation(String mode) {
        if (!"landscape".equals(mode) && !"release".equals(mode)) return "invalid";
        runOnUiThread(() -> {
            if (isFinishing() || isDestroyed()) return;
            if ("landscape".equals(mode)) {
                if (previousOrientation == null) previousOrientation = getRequestedOrientation();
                setRequestedOrientation(android.content.pm.ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE);
            } else if (previousOrientation != null) {
                setRequestedOrientation(previousOrientation);
                previousOrientation = null;
            }
        });
        return "queued";
    }

    // 私有快照、签名和系统另存为，不接受外部文件路径。
    public String fpsExport(String op) {
        return FpsApkExport.invoke(this, op);
    }

    // 仅应用内 JNI 可提交任务，Android Intent 不接收模型输入和密钥。
    public String mobileCode(String request) {
        if ("settings".equals(request)) {
            runOnUiThread(() -> MobileCodeSettings.show(this));
            return "ok";
        }
        return MobileCode.invoke(this, request);
    }

    public String editText(String message) {
        return textInput.exchange(message);
    }

    boolean commitTextKey(int code) {
        return EditorInputActions.commitKey(mSurfaceView, code);
    }

    void applyText(State value, boolean newField, boolean multiline,boolean secret) {
        EditorInputActions.apply(this, mSurfaceView, value, newField, multiline,secret);
    }

    @Override
    public void stateChanged(State state, boolean flag) {
        super.stateChanged(state, flag);
        if (textInput != null && textInput.receive(state)) editorTextChanged();
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        // API 35 强制边到边。让原生绘图表面只占系统栏、刘海和输入法之外的区域，
        // 这样触摸、键盘输入和 egui 的滚动视口都使用同一组实际尺寸。
        WindowCompat.setDecorFitsSystemWindows(getWindow(), false);
        View content = findViewById(android.R.id.content);
        content.setBackgroundColor(Color.WHITE);
        getWindow().setStatusBarColor(Color.TRANSPARENT);
        getWindow().setNavigationBarColor(Color.TRANSPARENT);
        WindowInsetsControllerCompat systemBars = WindowCompat.getInsetsController(getWindow(), content);
        systemBars.setAppearanceLightStatusBars(true);
        systemBars.setAppearanceLightNavigationBars(true);
        ViewCompat.setOnApplyWindowInsetsListener(content, (view, windowInsets) -> {
            Insets safe = windowInsets.getInsets(WindowInsetsCompat.Type.systemBars()
                    | WindowInsetsCompat.Type.displayCutout() | WindowInsetsCompat.Type.ime());
            if (view.getPaddingLeft() != safe.left || view.getPaddingTop() != safe.top
                    || view.getPaddingRight() != safe.right || view.getPaddingBottom() != safe.bottom) {
                view.setPadding(safe.left, safe.top, safe.right, safe.bottom);
            }
            return windowInsets;
        });
        ViewCompat.requestApplyInsets(content);
        // 系统返回沿当前编辑页退出，未保存内容与正在提交的请求由 Rust 统一判定。
        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override public void handleOnBackPressed() { editorBack(); }
        });
    }

    // JNI 按请求 ID 与 SAF 交接，Activity 仅转发本机文档选择状态。
    public String beginSelection(String requestId) {
        return docs.beginSelection(requestId);
    }

    public String pollSelection(String requestId) {
        return docs.pollSelection(requestId);
    }

    public void releaseSelection(String requestId) {
        docs.releaseSelection(requestId);
    }

    public String signingIdentity(String operation) {
        return LocalSigningIdentity.invoke(getApplicationContext(), operation);
    }

    // 签名作业只在后台队列执行，事件线程只返回工单。
    public String apkExportHost(String method, String requestJson) {
        if ("publish".equals(method)) return apkDocuments.begin(this, requestJson);
        if ("reconcile".equals(method)) return ApkDocumentWriter.beginReconcile(this, requestJson);
        return ApkExportHost.submit(getApplicationContext(), method, requestJson);
    }

    public String apkExportHostPoll(String ticket) {
        String document = apkDocuments.poll(ticket);
        return document != null ? document : ApkExportHost.poll(ticket);
    }

    // 旧作业 URI 只由私有作业读取端登记到宿主，不进入结果页。
    public String apkExportRegisterLegacy(String payload) { return ApkDocumentWriter.registerLegacy(payload); }
    public String apkExportDestinationStatus(String jobId) { return ApkDocumentWriter.destinationStatus(this, jobId); }
    public String apkExportReconcile(String request) { return ApkDocumentWriter.beginReconcile(this, request); }

    // 结果页“打开”：把已写出的文档交给系统安装器或可打开它的应用。
    public String apkExportOpen(String jobId) {
        // 只返回异步工单；读回验证和实际打开结果由工单轮询报告。
        return ApkDocumentWriter.beginOpen(this, jobId);
    }

    // 仅返回系统安装的 base APK 来源，DEX 字节仍由 Rust 只读核验。
    public String editorApkSource() {
        try { return getApplicationInfo().sourceDir; }
        catch (Exception failure) { return null; }
    }

    // 索引来自系统签名 APK；其内容和引用的安装清单仍由 Rust 逐项核验。
    public String apkExportIndex() {
        try (java.io.InputStream in = getAssets().open("apk-export/current.json");
             java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream()) {
            byte[] buffer = new byte[8192];
            for (int n; (n = in.read(buffer)) != -1;) {
                if (n > 1048576 - out.size()) return null;
                out.write(buffer, 0, n);
            }
            return java.nio.charset.StandardCharsets.UTF_8.newDecoder()
                    .onMalformedInput(java.nio.charset.CodingErrorAction.REPORT)
                    .onUnmappableCharacter(java.nio.charset.CodingErrorAction.REPORT)
                    .decode(java.nio.ByteBuffer.wrap(out.toByteArray())).toString();
        } catch (Exception failure) {
            // 安装包缺材料或读取失败都记入日志，宿主据空返回值按“材料缺失”处理。
            android.util.Log.e("GameGenApkExport", "index read failed", failure);
            return null;
        }
    }

    // 只建立临时目录；Rust 完整核验后才允许发布为正式代次。
    public synchronized String stageApkExport(String generation) {
        if (generation == null || !generation.matches("[A-Za-z0-9][A-Za-z0-9_.-]{0,63}")
                || generation.contains("..")) return null;
        java.nio.file.Path temporary = null;
        try {
            java.nio.file.Path root = getCacheDir().toPath().resolve("apk-export");
            if (java.nio.file.Files.exists(root, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                if (java.nio.file.Files.isSymbolicLink(root)
                        || !java.nio.file.Files.isDirectory(root, java.nio.file.LinkOption.NOFOLLOW_LINKS)) return null;
            } else {
                try { java.nio.file.Files.createDirectory(root); }
                catch (java.nio.file.FileAlreadyExistsException collision) {
                    if (java.nio.file.Files.isSymbolicLink(root)
                            || !java.nio.file.Files.isDirectory(root, java.nio.file.LinkOption.NOFOLLOW_LINKS)) return null;
                }
            }
            java.nio.file.Path destination = root.resolve(generation);
            if (java.nio.file.Files.exists(destination, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
                if (java.nio.file.Files.isSymbolicLink(destination)
                        || !java.nio.file.Files.isDirectory(destination, java.nio.file.LinkOption.NOFOLLOW_LINKS)) return null;
                try (java.util.stream.Stream<java.nio.file.Path> paths = java.nio.file.Files.walk(destination)) {
                    if (paths.anyMatch(java.nio.file.Files::isSymbolicLink)) return null;
                }
                return destination.toAbsolutePath().toString();
            }
            temporary = java.nio.file.Files.createTempDirectory(root, ".apk-stage-" + generation + "-");
            final android.content.res.AssetManager assets = getAssets();
            class Copy {
                int count;
                void item(String name, java.nio.file.Path target, int depth) throws java.io.IOException {
                    if (depth > 64 || ++count > 65536) throw new java.io.IOException("APK assets limit");
                    java.io.InputStream opened = null;
                    try { opened = assets.open(name); } catch (java.io.IOException notFile) { /* 可能是目录。 */ }
                    if (opened != null) {
                        try (java.io.InputStream input = opened;
                             java.io.OutputStream output = java.nio.file.Files.newOutputStream(target,
                                     java.nio.file.StandardOpenOption.CREATE_NEW, java.nio.file.StandardOpenOption.WRITE)) {
                            byte[] buffer = new byte[65536];
                            for (int n; (n = input.read(buffer)) != -1;) output.write(buffer, 0, n);
                        }
                        return;
                    }
                    String[] children = assets.list(name);
                    if (children == null || children.length == 0) throw new java.io.IOException("APK asset missing");
                    java.nio.file.Files.createDirectory(target);
                    for (String child : children) {
                        if (!child.matches("[A-Za-z0-9_-][A-Za-z0-9_.-]{0,254}")
                                || child.endsWith(".") || child.contains("..")) throw new java.io.IOException("APK asset path");
                        item(name + "/" + child, target.resolve(child), depth + 1);
                    }
                }
            }
            String base = "apk-export/generations/" + generation;
            String[] children = assets.list(base);
            if (children == null || children.length == 0) return null;
            Copy copier = new Copy();
            for (String child : children) {
                if (!child.matches("[A-Za-z0-9_-][A-Za-z0-9_.-]{0,254}")
                        || child.endsWith(".") || child.contains("..")) return null;
                copier.item(base + "/" + child, temporary.resolve(child), 1);
            }
            // 所有权交给 Rust；失败由接收方清理，成功后原子发布。
            String stagedPath = temporary.toAbsolutePath().toString();
            temporary = null;
            return stagedPath;
        } catch (Exception failure) {
            android.util.Log.e("GameGenApkExport", "stage failed: " + generation, failure);
            return null;
        } finally {
            if (temporary != null) {
                try (java.util.stream.Stream<java.nio.file.Path> paths = java.nio.file.Files.walk(temporary)) {
                    paths.sorted(java.util.Comparator.reverseOrder()).forEach(path -> {
                        try { java.nio.file.Files.deleteIfExists(path); } catch (java.io.IOException ignored) { }
                    });
                } catch (java.io.IOException ignored) { }
            }
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        if (!apkDocuments.result(requestCode, resultCode, data) && !docs.result(requestCode, resultCode, data)) {
            super.onActivityResult(requestCode, resultCode, data);
        }
    }

    @Override
    protected void onDestroy() {
        try {
            apkDocuments.close();
            docs.close();
        } finally {
            super.onDestroy();
        }
    }
}
