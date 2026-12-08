package com.aimeta.gamegen;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.provider.OpenableColumns;
import org.json.JSONObject;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.security.MessageDigest;
import java.util.Locale;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * 把已验签的 APK 写到用户在系统选择器中新建的文档；关闭后按原地址重开，核对长度与摘要。
 * 事件线程只发起选择，写入与读回在独立执行器完成；工单回执保留到进程结束。
 */
final class ApkDocumentWriter {
    private static final int CREATE = 0x4750;
    private static final long LIMIT = 268435456L;
    private static final String PENDING = "{\"status\":\"pending\"}";
    // 工单与在途选择器属于进程：Activity 在同一进程内重建后，选择器返回仍能找到原工单。
    private static volatile Activity activity;
    private static final ExecutorService IO = Executors.newSingleThreadExecutor();
    private static final ConcurrentHashMap<String, String> TICKETS = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<String, JSONObject> REQUESTS = new ConcurrentHashMap<>();
    private static String awaiting;

    ApkDocumentWriter(Activity current) { activity = current; }

    private static Activity activity() {
        Activity current = activity;
        if (current == null) throw new IllegalStateException("APK_HOST_UNAVAILABLE");
        return current;
    }

    private static String ticket(String id) { return "{\"ticket\":\"" + id + "\"}"; }

    private static String failed(String code) { return failed(code, null); }

    /** 目的地一经确定就随失败回执保留：外部文档可能已部分或完整写出，调用方据此对账。 */
    private static String failed(String code, String locator) {
        try {
            JSONObject body = new JSONObject().put("status", "failed").put("code", code);
            if (locator != null && !locator.isEmpty()) body.put("grantLocator", locator);
            return body.toString();
        } catch (Exception invalid) {
            return "{\"status\":\"failed\",\"code\":\"" + code + "\"}";
        }
    }

    private static String hex(byte[] bytes) {
        StringBuilder text = new StringBuilder();
        for (byte value : bytes) text.append(String.format(Locale.ROOT, "%02x", value & 0xff));
        return text.toString();
    }

    private static String digest(Path path) throws Exception {
        if (Files.size(path) > LIMIT) throw new IOException("APK_SIZE_LIMIT");
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        try (InputStream input = Files.newInputStream(path, LinkOption.NOFOLLOW_LINKS)) {
            byte[] block = new byte[65536];
            for (int n; (n = input.read(block)) != -1; ) digest.update(block, 0, n);
        }
        return "sha256:" + hex(digest.digest());
    }

    // 只能访问应用私有根内的规范路径，逐层拒绝符号链接；与签名作业使用同一范围。
    private static Path privateFile(Activity context, String text) throws IOException {
        Path path = Paths.get(text);
        if (!path.isAbsolute() || !path.equals(path.normalize())) throw new IOException("APK_SLOT_INVALID");
        Path canonical = path.toFile().getCanonicalFile().toPath();
        Path root = null;
        for (java.io.File directory : new java.io.File[]{context.getNoBackupFilesDir(), context.getCacheDir()}) {
            Path candidate = directory.getCanonicalFile().toPath();
            if (canonical.startsWith(candidate) && !canonical.equals(candidate)) { root = candidate; break; }
        }
        if (root == null || !path.equals(canonical) || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) {
            throw new IOException("APK_SLOT_INVALID");
        }
        Path current = root;
        for (Path part : root.relativize(path)) {
            current = current.resolve(part);
            if (Files.isSymbolicLink(current)) throw new IOException("APK_SLOT_INVALID");
        }
        return path;
    }

    // 默认文件名只保留安全字符；用户可在选择器里改名。
    private static String title(String suggested) {
        // 保留中文等多语言名称，只替换路径分隔符和文件名禁用字符。
        String name = suggested.replaceAll("[\\p{Cntrl}/\\\\:*?\"<>|]", "_");
        while (name.startsWith(".") || name.startsWith("-")) name = name.substring(1);
        // 空名或只含前导标点时使用可见名称，避免生成隐藏的“.apk”。
        if (name.isEmpty()) name = "game";
        if (name.codePointCount(0, name.length()) > 120) name = name.substring(0, name.offsetByCodePoints(0, 120));
        if (!name.endsWith(".apk")) name = name + ".apk";
        return name;
    }

    private static String displayName(Uri uri) {
        try (android.database.Cursor cursor = activity.getContentResolver().query(
                uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) return cursor.getString(0);
        } catch (RuntimeException ignored) { }
        String last = uri.getLastPathSegment();
        return last == null ? uri.toString() : last;
    }

    /** 发起系统“新建文档”选择；写出前先核对私有签名产物，用户选好位置后不再变更来源。 */
    synchronized String begin(Activity caller, String request) {
        String id = UUID.randomUUID().toString();
        if (awaiting != null) {
            TICKETS.put(id, failed("SAF_PICKER_BUSY"));
            return ticket(id);
        }
        TICKETS.put(id, PENDING);
        try {
            JSONObject body = new JSONObject(request);
            Path signed = privateFile(caller, body.getString("signedPath"));
            String expectedSha = body.getString("expectedSha256");
            long expectedBytes = body.getLong("expectedBytes");
            // 事件线程只做路径与长度核对；内容摘要在独立执行器里、写出之前计算。
            if (!expectedSha.matches("sha256:[0-9a-f]{64}") || expectedBytes <= 0 || expectedBytes > LIMIT
                    || Files.size(signed) != expectedBytes) {
                TICKETS.put(id, failed("SAF_SOURCE_MISMATCH"));
                return ticket(id);
            }
            body.put("signedPath", signed.toString());
            REQUESTS.put(id, body);
            awaiting = id;
            String title = title(body.optString("suggestedName", "game.apk"));
            final Activity current = activity();
            current.runOnUiThread(() -> {
                synchronized (ApkDocumentWriter.class) {
                    if (!id.equals(awaiting)) return;
                    Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT)
                            .addCategory(Intent.CATEGORY_OPENABLE)
                            .setType("application/vnd.android.package-archive")
                            .putExtra(Intent.EXTRA_TITLE, title);
                    try {
                        current.startActivityForResult(intent, CREATE);
                    } catch (RuntimeException unavailable) {
                        awaiting = null;
                        REQUESTS.remove(id);
                        TICKETS.put(id, failed("SAF_UNAVAILABLE"));
                    }
                }
            });
        } catch (Exception invalid) {
            if (id.equals(awaiting)) {
                awaiting = null;
                REQUESTS.remove(id);
            }
            TICKETS.put(id, failed("SAF_REQUEST_INVALID"));
        }
        return ticket(id);
    }

    /** 选择器返回：取消没有任何效果；其余结果在写入并读回后回执。 */
    synchronized boolean result(int code, int result, Intent data) {
        if (code != CREATE) return false;
        String id = awaiting;
        awaiting = null;
        if (id == null) return true;
        Uri uri = data == null ? null : data.getData();
        if (result != Activity.RESULT_OK || uri == null || !"content".equals(uri.getScheme())) {
            REQUESTS.remove(id);
            TICKETS.put(id, failed("SAF_CANCELLED"));
            return true;
        }
        JSONObject body = REQUESTS.remove(id);
        IO.submit(() -> write(id, body, uri));
        return true;
    }

    /** 只查询本类的工单；不属于本类时返回 null，由调用方继续查询其它工单。 */
    String poll(String id) {
        if (id == null || !id.matches("[0-9a-f-]{36}")) return null;
        return TICKETS.get(id);
    }

    void close() { }

    private static synchronized void fail(String id, String code, Uri destination) {
        TICKETS.put(id, failed(code, destination == null ? null : destination.toString()));
    }

    private void write(String id, JSONObject body, Uri uri) {
        try {
            Path signed = privateFile(activity(), body.getString("signedPath"));
            String expectedSha = body.getString("expectedSha256");
            long expectedBytes = body.getLong("expectedBytes");
            if (Files.size(signed) != expectedBytes || !digest(signed).equals(expectedSha)) {
                fail(id, "SAF_SOURCE_MISMATCH", null);
                return;
            }
            long written = 0;
            byte[] block = new byte[65536];
            try (InputStream in = Files.newInputStream(signed, LinkOption.NOFOLLOW_LINKS);
                 OutputStream out = activity().getContentResolver().openOutputStream(uri, "wt")) {
                if (out == null) throw new IOException("SAF_WRITE_FAILED");
                for (int n; (n = in.read(block)) != -1; ) {
                    out.write(block, 0, n);
                    written += n;
                }
                out.flush();
            }
            // 关闭后按原地址重开读回：长度与摘要都必须等于验签阶段的产物。
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            long total = 0;
            try (InputStream in = activity().getContentResolver().openInputStream(uri)) {
                if (in == null) throw new IOException("SAF_READBACK_FAILED");
                for (int n; (n = in.read(block)) != -1; ) {
                    total += n;
                    digest.update(block, 0, n);
                }
            }
            String sha = "sha256:" + hex(digest.digest());
            if (written != expectedBytes || total != expectedBytes || !sha.equals(expectedSha)) {
                fail(id, "SAF_READBACK_MISMATCH", uri);
                return;
            }
            JSONObject identity = new JSONObject().put("uri", uri.toString()).put("name", displayName(uri)).put("bytes", total);
            JSONObject reply = new JSONObject().put("ok", true)
                    .put("grantLocator", uri.toString())
                    .put("outputScopeHash", "sha256:" + hex(MessageDigest.getInstance("SHA-256")
                            .digest(uri.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8))))
                    .put("documentIdentity", identity)
                    .put("readbackSha256", sha)
                    .put("readbackBytes", total);
            TICKETS.put(id, new JSONObject().put("status", "done").put("reply", reply).toString());
        } catch (Exception failure) {
            fail(id, "SAF_WRITE_FAILED", uri);
        }
    }
}
