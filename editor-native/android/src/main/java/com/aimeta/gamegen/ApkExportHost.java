package com.aimeta.gamegen;

import android.content.Context;
import com.aimeta.gamegen.signer.AndroidApkSigner;
import com.aimeta.gamegen.signer.ApkIdentity;
import com.aimeta.gamegen.signer.ApkReadOnlyVerifier;
import com.aimeta.gamegen.signer.ApkV2Signer;
import org.json.JSONObject;

import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.nio.file.StandardOpenOption;
import java.security.MessageDigest;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** 应用私有导出工单；工单回执保留到进程结束。 */
final class ApkExportHost {
    private static final ExecutorService WORKER = Executors.newSingleThreadExecutor();
    private static final ConcurrentHashMap<String, String> TICKETS = new ConcurrentHashMap<>();
    private static final String PENDING = "{\"status\":\"pending\"}";

    private ApkExportHost() {}

    static String submit(Context context, String method, String request) {
        if (!"sign".equals(method) && !"verify".equals(method)) return "{\"error\":\"INVALID_METHOD\"}";
        String ticket = UUID.randomUUID().toString();
        TICKETS.put(ticket, PENDING);
        try {
            WORKER.execute(() -> {
                String result;
                try {
                    JSONObject body = new JSONObject(request);
                    JSONObject reply = "sign".equals(method) ? sign(context, body) : verify(context, body);
                    result = new JSONObject().put("status", "done").put("reply", reply).toString();
                } catch (Exception error) {
                    result = "{\"status\":\"failed\",\"code\":\"HOST_REQUEST_FAILED\"}";
                }
                TICKETS.put(ticket, result);
            });
            return new JSONObject().put("ticket", ticket).toString();
        } catch (Exception failure) {
            TICKETS.put(ticket, "{\"status\":\"failed\",\"code\":\"HOST_QUEUE_FAILED\"}");
            return "{\"ticket\":\"" + ticket + "\"}";
        }
    }

    static String poll(String ticket) {
        if (ticket == null) return "{\"status\":\"failed\",\"code\":\"TICKET_UNKNOWN\"}";
        String result = TICKETS.get(ticket);
        return result == null ? "{\"status\":\"failed\",\"code\":\"TICKET_UNKNOWN\"}" : result;
    }

    private static JSONObject failure(String code) throws Exception {
        return new JSONObject().put("ok", false).put("code", code);
    }

    // 只能访问应用私有根内的规范路径，逐层拒绝符号链接。
    private static Path privatePath(Context context, String text, boolean existing) throws Exception {
        Path path = Paths.get(text);
        if (!path.isAbsolute() || !path.equals(path.normalize())) throw new IllegalArgumentException("APK_SLOT_INVALID");
        Path canonical = path.toFile().getCanonicalFile().toPath();
        Path chosen = null;
        for (java.io.File directory : new java.io.File[]{context.getNoBackupFilesDir(), context.getCacheDir()}) {
            Path declared = directory.toPath().toAbsolutePath().normalize();
            Path root = directory.getCanonicalFile().toPath();
            // 系统提供的数据根可能存在平台别名，但根内的任一链接都不接受。
            Path base = path.startsWith(declared) ? declared : root;
            if (path.startsWith(base) && !path.equals(base)
                    && canonical.equals(root.resolve(base.relativize(path)).normalize())) {
                chosen = base;
                break;
            }
        }
        if (chosen == null) throw new IllegalArgumentException("APK_SLOT_INVALID");
        Path current = chosen;
        for (Path part : chosen.relativize(path)) {
            current = current.resolve(part);
            if (Files.isSymbolicLink(current)) throw new IllegalArgumentException("APK_SLOT_INVALID");
        }
        if (existing && !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) throw new IllegalArgumentException("APK_SLOT_INVALID");
        if (!existing && Files.exists(path, LinkOption.NOFOLLOW_LINKS)) throw new IllegalArgumentException("APK_SLOT_INVALID");
        return canonical;
    }

    private static String digest(Path path) throws Exception {
        return digest(path, 268435456L);
    }

    private static String digest(Path path, long limit) throws Exception {
        if (Files.size(path) > limit) throw new IllegalArgumentException("APK_SIZE_LIMIT");
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        try (InputStream input = Files.newInputStream(path, LinkOption.NOFOLLOW_LINKS)) {
            byte[] buffer = new byte[65536];
            int read;
            while ((read = input.read(buffer)) != -1) digest.update(buffer, 0, read);
        }
        StringBuilder result = new StringBuilder("sha256:");
        for (byte value : digest.digest()) result.append(String.format(java.util.Locale.ROOT, "%02x", value & 0xff));
        return result.toString();
    }

    private static JSONObject sign(Context context, JSONObject request) throws Exception {
        Path staged = null;
        boolean stagedOwned = false;
        try {
            Path unsigned = privatePath(context, request.getString("unsignedPath"), true);
            Path signed = privatePath(context, request.getString("signedPath"), false);
            Path root = context.getNoBackupFilesDir().getCanonicalFile().toPath().resolve("apk-slots");
            if (!unsigned.startsWith(root) || !signed.startsWith(root)) return failure("APK_SLOT_INVALID");
            Path original = root.relativize(unsigned);
            Path destination = root.relativize(signed);
            if (!unsigned.getFileName().toString().equals("unsigned.apk") ||
                    !signed.getFileName().toString().equals("signed.apk") || original.getNameCount() != 3 ||
                    destination.getNameCount() != 3 || !original.getName(0).equals(destination.getName(0)) ||
                    !original.getName(1).toString().equals("attempt-1") ||
                    !destination.getName(1).toString().matches("attempt-[1-9][0-9]*")) {
                return failure("APK_SLOT_INVALID");
            }
            JSONObject value = request.getJSONObject("identity");
            ApkIdentity identity = new ApkIdentity(value.getString("packageId"), value.getLong("versionCode"), value.getString("versionName"));
            AndroidApkSigner signer = LocalSigningIdentity.openForSigning(context);
            String certificate = request.getString("certificateSha256");
            if (!signer.describe().certificateSha256.equals(certificate)) return failure("APK_CERTIFICATE_CHANGED");
            String unsignedHash = digest(unsigned);
            if (!unsigned.getParent().equals(signed.getParent())) {
                // 原签名器只读取同槽的 unsigned.apk，重试需独占创建临时副本并核对字节。
                staged = signed.getParent().resolve("unsigned.apk");
                try (InputStream input = Files.newInputStream(unsigned, LinkOption.NOFOLLOW_LINKS);
                     java.io.OutputStream output = Files.newOutputStream(staged, StandardOpenOption.CREATE_NEW,
                             StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS)) {
                    stagedOwned = true;
                    byte[] block = new byte[65536];
                    long total = 0;
                    for (int n; (n = input.read(block)) != -1;) {
                        total += n;
                        if (total > 268435456L) throw new java.io.IOException("APK_SIZE_LIMIT");
                        output.write(block, 0, n);
                    }
                }
                if (!digest(staged).equals(unsignedHash)) return failure("APK_UNSIGNED_INPUT_MISMATCH");
            }
            AndroidApkSigner.VerifiedApk proof = signer.signDevelopment(context, signed.getParent(), identity,
                    value.getString("label"), unsignedHash, certificate, AndroidApkSigner.Intent.CREATE_OR_REPRODUCE, null);
            return new JSONObject().put("ok", true).put("signedApkSha256", proof.evidence.sha256)
                    .put("signedApkBytes", proof.evidence.bytes).put("certificateSha256", proof.evidence.certificateSha256);
        } catch (IllegalArgumentException error) {
            return failure("APK_SLOT_INVALID");
        } catch (java.security.GeneralSecurityException error) {
            String code = error.getMessage();
            return failure(code != null && code.matches("[A-Z][A-Z0-9_]{1,79}") ? code : "APK_SIGN_FAILED");
        } catch (Exception error) {
            return failure("APK_SIGN_FAILED");
        } finally {
            if (stagedOwned) Files.deleteIfExists(staged);
        }
    }

    private static JSONObject verify(Context context, JSONObject request) throws Exception {
        try {
            Path signed = privatePath(context, request.getString("signedPath"), true);
            JSONObject value = request.getJSONObject("identity");
            ApkIdentity identity = new ApkIdentity(value.getString("packageId"), value.getLong("versionCode"), value.getString("versionName"));
            String label = value.getString("label");
            ApkV2Signer.Evidence proof = ApkReadOnlyVerifier.verify(context, signed, identity, label,
                    request.getString("certificateSha256"), request.getString("unsignedApkSha256"));
            // verifierBuild 是实际安装的编辑器 base APK 原字节摘要，不冒充源码构建收据。
            String verifierBuild = digest(Paths.get(context.getApplicationInfo().sourceDir), Long.MAX_VALUE);
            JSONObject apkIdentity = new JSONObject().put("packageId", identity.applicationId)
                    .put("versionCode", identity.versionCode).put("versionName", identity.versionName).put("label", label);
            // 报告按固定键序和紧凑 UTF-8 生成，可由回执中的同名值重建。
            String report = "{\"apkIdentity\":{\"label\":" + JSONObject.quote(label)
                    + ",\"packageId\":" + JSONObject.quote(identity.applicationId)
                    + ",\"versionCode\":" + identity.versionCode
                    + ",\"versionName\":" + JSONObject.quote(identity.versionName)
                    + "},\"certificateSha256\":" + JSONObject.quote(proof.certificateSha256)
                    + ",\"signedApkBytes\":" + proof.bytes
                    + ",\"signedApkSha256\":" + JSONObject.quote(proof.sha256)
                    + ",\"unsignedApkSha256\":" + JSONObject.quote(proof.unsignedSha256)
                    + ",\"verifierBuild\":" + JSONObject.quote(verifierBuild) + "}";
            byte[] reportDigest = MessageDigest.getInstance("SHA-256").digest(report.getBytes(java.nio.charset.StandardCharsets.UTF_8));
            StringBuilder reportSha = new StringBuilder("sha256:");
            for (byte part : reportDigest) reportSha.append(String.format(java.util.Locale.ROOT, "%02x", part & 0xff));
            return new JSONObject().put("ok", true).put("signedApkSha256", proof.sha256)
                    .put("signedApkBytes", proof.bytes).put("certificateSha256", proof.certificateSha256)
                    .put("unsignedApkSha256", proof.unsignedSha256).put("apkIdentity", apkIdentity)
                    .put("verifierBuild", verifierBuild).put("reportSha256", reportSha.toString());
        } catch (IllegalArgumentException error) {
            return failure("APK_SLOT_INVALID");
        } catch (java.security.GeneralSecurityException error) {
            String code = error.getMessage();
            return failure(code != null && code.matches("[A-Z][A-Z0-9_]{1,79}") ? code : "APK_VERIFY_FAILED");
        } catch (Exception error) {
            return failure("APK_VERIFY_FAILED");
        }
    }
}
