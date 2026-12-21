package com.aimeta.gamegen;

import android.app.Instrumentation;
import android.content.Context;
import android.os.Bundle;
import android.os.Looper;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.InputStream;

/** 在目标 APK 进程内执行真实 Rust connect_store，不使用测试存储回调。 */
public final class OfflineStoreHostProbeInstrumentation extends Instrumentation {
    private String codingTaskId;
    private String originalTaskId;
    @Override public void onCreate(Bundle arguments) {
        super.onCreate(arguments);
        // 只接收非敏感任务号。测试参数永远不承载外部地址、授权头或模型正文。
        codingTaskId = arguments == null ? "" : arguments.getString("codingTaskId", "");
        originalTaskId = arguments == null ? "" : arguments.getString("originalTaskId", "");
        start();
    }

    @Override public void onStart() {
        Bundle result = new Bundle();
        Thread worker = new Thread(() -> {
            String report;
            try {
                if (Looper.myLooper() == Looper.getMainLooper()) throw new IllegalStateException("probe on main");
                Context target = getTargetContext();
                File privateRoot = target.getFilesDir();
                if (!new File(privateRoot, "projects").isDirectory()
                        && !new File(privateRoot, "projects").mkdirs()) {
                    throw new IllegalStateException("projects directory unavailable");
                }
                byte[] manifest;
                try (InputStream input = target.getAssets().open("native-runtime-bundle.json")) {
                    ByteArrayOutputStream output = new ByteArrayOutputStream();
                    byte[] buffer = new byte[4096];
                    for (int count; (count = input.read(buffer)) >= 0; ) output.write(buffer, 0, count);
                    manifest = output.toByteArray();
                }
                String library = target.getApplicationInfo().nativeLibraryDir
                        + "/libgamegen_editor_native.so";
                System.load(library);
                // 主体和槽由 Rust 在 noBackup 私有库首次登记，后续复用原 UUID。
                File scopeRoot = target.getNoBackupFilesDir();
                if (!scopeRoot.isDirectory() && !scopeRoot.mkdirs()) {
                    throw new IllegalStateException("scope directory unavailable");
                }
                // 查询使用单独参数。已经完成的任务只允许回读，不允许回退成新任务。
                if (!originalTaskId.isEmpty() && !codingTaskId.isEmpty()) {
                    throw new IllegalArgumentException("conflicting probe modes");
                }
                report = runProbe(target, manifest, privateRoot.getCanonicalPath(),
                        scopeRoot.getCanonicalPath(), "01a1d8ab-37ad-4652-a9b5-5ab0d0ef7a80", codingTaskId, originalTaskId);
            } catch (Throwable error) {
                report = "OPENCODE_STORE_HOST_PROBE_FAILED: " + error;
            }
            result.putString("stream", report);
            finish(report.startsWith("OPENCODE_STORE_HOST_PROBE_FAILED") ? 1 : 0, result);
        }, "OpenCodeStoreHostProbe");
        worker.start();
    }

    private static native String runProbe(Context context, byte[] manifest, String privateRoot,
            String scopeRoot, String projectId, String codingTaskId, String originalTaskId);
}