package com.aimeta.gamegen;

import android.content.Intent;
import android.graphics.Color;
import android.os.Bundle;
import android.view.View;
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
    private static native void editorBack();
    private static native void editorTextChanged();
    private final EditorTextInput textInput = new EditorTextInput(this);

    @Override
    protected InputEnabledSurfaceView createSurfaceView() {
        InputEnabledSurfaceView surface = super.createSurfaceView();
        EditorInputActions.install(this, surface);
        return surface;
    }

    public String editText(String message) {
        return textInput.exchange(message);
    }

    void applyText(State value, boolean newField, boolean multiline) {
        EditorInputActions.apply(this, mSurfaceView, value, newField, multiline);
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
            return null;
        }
    }

    // 先复制到新建私有目录，再以不覆盖已有代次的方式发布；Rust 在使用前重核全部字节。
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
            temporary = java.nio.file.Files.createTempDirectory(root, ".apk-stage-");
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
            // 不传 REPLACE_EXISTING：其他作业已创建目标时必须失败并保留其内容。
            java.nio.file.Files.move(temporary, destination);
            temporary = null;
            return destination.toAbsolutePath().toString();
        } catch (Exception failure) {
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
        if (!docs.result(requestCode, resultCode, data)) {
            super.onActivityResult(requestCode, resultCode, data);
        }
    }

    @Override
    protected void onDestroy() {
        try {
            docs.close();
        } finally {
            super.onDestroy();
        }
    }
}
