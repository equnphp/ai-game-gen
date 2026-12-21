package com.aimeta.gamegen;

import android.content.Context;
import com.aimeta.gamegen.signer.AndroidApkSigner;
import com.aimeta.gamegen.signer.ApkV2Signer;
import org.json.JSONObject;

import java.io.BufferedOutputStream;
import java.io.ByteArrayInputStream;
import java.io.FilterOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.security.DigestOutputStream;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.zip.CRC32;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;
import java.util.zip.ZipOutputStream;

/** 从已安装的可信播放器壳和本次已确认的固定快照生成独立开发 APK。 */
final class FpsApkExport {
    private static final ExecutorService IO = Executors.newSingleThreadExecutor();
    private static volatile String status = "idle";
    private static volatile ApkV2Signer.Evidence proof;
    private static final int LIMIT = 256 * 1024 * 1024;
    private static final int LEVEL_LIMIT = 1024 * 1024;
    private static final String GAME = "game.apk";
    private static final String LEVEL = "assets/fps-level.json";
    private static final String[] LIBS = {"libgamegen_editor_native.so", "libc++_shared.so"};
    private static final LinkOption NOFOLLOW = LinkOption.NOFOLLOW_LINKS;

    private FpsApkExport() {}

    // build 由“创建或使用本机开发身份并签名”的明确操作触发。poll 不会发起签名或选目录。
    static synchronized String invoke(GameGenActivity activity, String command) {
        if ("poll".equals(command) || "busy".equals(status)) return status;
        boolean save = "save".equals(command);
        if (!save && !"build".equals(command)) return "error:FPS_COMMAND";
        if (save && proof == null) return "error:FPS_NO_BUILD";
        Context context = activity.getApplicationContext();
        status = "busy";
        IO.execute(() -> {
            String result;
            try {
                Path root = context.getFilesDir().toPath().resolve("fps-export");
                if (!Files.isDirectory(root, NOFOLLOW)) throw new IOException("FPS_STORAGE");
                if (save) {
                    saveDocument(activity, root.resolve(GAME), proof);
                    result = "saved";
                } else {
                    proof = build(context, root);
                    result = "done";
                }
            } catch (Exception error) {
                // 不向脚本、日志或 UI 暴露私有目录、证书句柄、URI 或提供方异常。
                String code = error.getMessage();
                result = "error:" + (code != null && code.matches("(FPS|APK|SAF|SIGNING)_[A-Z0-9_]+")
                        ? code : "FPS_BUILD_FAILED");
            }
            status = result;
        });
        return "busy";
    }

    private static byte[] readLevel(Path file) throws Exception {
        if (!Files.isRegularFile(file, NOFOLLOW)) throw new IOException("FPS_LEVEL_MISSING");
        long size = Files.size(file);
        if (size <= 0 || size > LEVEL_LIMIT) throw new IOException("FPS_LEVEL_SIZE");
        byte[] level = new byte[(int) size];
        try (InputStream in = Files.newInputStream(file, NOFOLLOW)) {
            for (int offset = 0; offset < level.length;) {
                int n = in.read(level, offset, level.length - offset);
                if (n <= 0) throw new IOException("FPS_LEVEL_CHANGED");
                offset += n;
            }
            if (in.read() != -1) throw new IOException("FPS_LEVEL_CHANGED");
        }
        // Rust 已校验场景与规则。此处再核对最外层，不接受指向宿主或另一个工程的输入。
        JSONObject data = new JSONObject(StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(level)).toString());
        String mode = data.getString("mode");
        JSONObject scene = data.getJSONObject("scene");
        if (data.length() != 6 || !"gg-fps-player/1".equals(data.getString("format"))
                || !("combat".equals(mode) || "range".equals(mode))
                || !data.getString("snapshot").matches("sha256:[a-f0-9]{64}")
                || data.getInt("locale") < 0 || data.getInt("locale") > 6
                || !"scene3d".equals(scene.getString("kind")) || scene.getInt("schemaVersion") != 1
                || !scene.getString("documentId").equals(data.getJSONObject("rules").getString("sceneDocumentId"))) {
            throw new IOException("FPS_LEVEL_INVALID");
        }
        return level;
    }

    private static AndroidApkSigner identity(Context context) throws Exception {
        // 先复用既有身份，仅在确实缺失且用户已点击确认时走原有持久化的密钥申请。
        try {
            return LocalSigningIdentity.openForSigning(context);
        } catch (GeneralSecurityException e) {
            if (!"SIGNING_IDENTITY_ABSENT".equals(e.getMessage())) throw e;
        }
        String result = LocalSigningIdentity.invoke(context, "create");
        long until = android.os.SystemClock.elapsedRealtime() + 60000L;
        while (android.os.SystemClock.elapsedRealtime() < until) {
            JSONObject reply = new JSONObject(result);
            if ("ready".equals(reply.getString("status"))) return LocalSigningIdentity.openForSigning(context);
            if (!"pending".equals(reply.getString("status"))) {
                throw new IOException(reply.optString("code", "SIGNING_IDENTITY_UNAVAILABLE"));
            }
            Thread.sleep(100);
            result = LocalSigningIdentity.invoke(context, "status");
        }
        throw new IOException("SIGNING_IDENTITY_OUTCOME_UNKNOWN");
    }

    private static ApkV2Signer.Evidence build(Context context, Path root) throws Exception {
        byte[] level = readLevel(root.resolve("level.json"));
        Path slot = Files.createTempDirectory(root, ".fps-");
        Path unsigned = slot.resolve("unsigned.apk"), signed = slot.resolve("signed.apk");
        try {
            String hash = assemble(context, unsigned, level);
            ApkV2Signer.Evidence result = identity(context).signFpsDevelopment(context, slot, hash,
                    MessageDigest.getInstance("SHA-256").digest(level));
            // 签后独立验签成功才可一次替换。旧作品在组装或签名失败时仍然可取。
            Files.move(signed, root.resolve(GAME), StandardCopyOption.ATOMIC_MOVE,
                    StandardCopyOption.REPLACE_EXISTING);
            return result;
        } finally {
            for (Path item : new Path[]{unsigned, signed, slot}) {
                try { Files.deleteIfExists(item); } catch (IOException ignored) { }
            }
        }
    }

    private static String hex(byte[] digest) {
        StringBuilder result = new StringBuilder("sha256:");
        for (byte b : digest) result.append(String.format(Locale.ROOT, "%02x", b & 255));
        return result.toString();
    }

    private static String assemble(Context context, Path unsigned, byte[] level) throws Exception {
        MessageDigest sha = MessageDigest.getInstance("SHA-256");
        byte[] buffer = new byte[64 * 1024];
        Set<String> names = new HashSet<>();
        try (Position output = new Position(new DigestOutputStream(new BufferedOutputStream(
                     Files.newOutputStream(unsigned, StandardOpenOption.CREATE_NEW, NOFOLLOW)), sha));
             ZipOutputStream zip = new ZipOutputStream(output);
             ZipInputStream template = new ZipInputStream(context.getAssets().open("fps-template.apk"))) {
            // 模板由 assemble.py --template 生成，仅复制运行必需的未签名成员。签名块不属于 ZIP 成员。
            for (ZipEntry item; (item = template.getNextEntry()) != null;) {
                String name = item.getName();
                if (name.startsWith("META-INF/") || name.equals(LEVEL)) continue;
                if (!names.add(name) || names.size() > 8192 || item.getMethod() != ZipEntry.STORED
                        || !name.matches("[A-Za-z0-9_$+.-]+(?:/[A-Za-z0-9_$+.-]+)*")
                        || name.contains("../") || name.startsWith("lib/")) {
                    throw new IOException("FPS_TEMPLATE_INVALID");
                }
                write(zip, output.count, name, template, item.getSize(), item.getCrc(), 4, buffer);
            }
            CRC32 levelCrc = new CRC32();
            levelCrc.update(level);
            write(zip, output.count, LEVEL, new ByteArrayInputStream(level), level.length, levelCrc.getValue(), 4, buffer);
            Path libs = new java.io.File(context.getApplicationInfo().nativeLibraryDir).toPath();
            for (String name : LIBS) {
                Path lib = libs.resolve(name);
                if (!Files.isRegularFile(lib, NOFOLLOW)) throw new IOException("FPS_LIBRARY_MISSING");
                long size = Files.size(lib);
                if (size <= 0 || size > LIMIT - output.count) throw new IOException("APK_SIZE_LIMIT");
                CRC32 crc = new CRC32();
                try (InputStream source = Files.newInputStream(lib, NOFOLLOW)) {
                    for (int n; (n = source.read(buffer)) != -1;) crc.update(buffer, 0, n);
                }
                try (InputStream source = Files.newInputStream(lib, NOFOLLOW)) {
                    write(zip, output.count, "lib/arm64-v8a/" + name, source, size, crc.getValue(), 16384, buffer);
                }
            }
        }
        return hex(sha.digest());
    }

    // 固定时间避免写入扩展时间戳。按本地头的实际起点对齐数据，不依赖目录头大小。
    private static void write(ZipOutputStream zip, long at, String name, InputStream stream,
                              long size, long crc, int alignment, byte[] buffer) throws IOException {
        if (size < 0 || crc < 0 || size > LIMIT - at) throw new IOException("FPS_ENTRY_INVALID");
        ZipEntry entry = new ZipEntry(name);
        entry.setTime(946684800000L);
        entry.setMethod(ZipEntry.STORED);
        entry.setSize(size);
        entry.setCompressedSize(size);
        entry.setCrc(crc);
        int pad = (int) (-(at + 30 + name.getBytes(StandardCharsets.UTF_8).length) & (alignment - 1));
        if (pad > 0) {
            while (pad < 6) pad += alignment;
            entry.setExtra(ByteBuffer.allocate(pad).order(ByteOrder.LITTLE_ENDIAN)
                    .putShort((short) 0xd935).putShort((short) (pad - 4)).putShort((short) alignment).array());
        }
        zip.putNextEntry(entry);
        for (int n; (n = stream.read(buffer)) != -1;) zip.write(buffer, 0, n);
        zip.closeEntry();
    }

    private static final class Position extends FilterOutputStream {
        long count;
        Position(OutputStream target) { super(target); }
        @Override public void write(int b) throws IOException {
            if (++count > LIMIT) throw new IOException("APK_SIZE_LIMIT");
            out.write(b);
        }
        @Override public void write(byte[] data, int offset, int length) throws IOException {
            if ((count += length) > LIMIT) throw new IOException("APK_SIZE_LIMIT");
            out.write(data, offset, length);
        }
    }

    // 仅在用户另行请求保存时打开系统选择器。沿用已有 SAF 授权、写后回读和目的地对账。
    private static void saveDocument(GameGenActivity activity, Path game, ApkV2Signer.Evidence expected)
            throws Exception {
        if (!Files.isRegularFile(game, NOFOLLOW)) throw new IOException("FPS_NO_BUILD");
        Path cache = activity.getCacheDir().getCanonicalFile().toPath();
        Path source = Files.createTempFile(cache, ".fps-publish-", ".apk");
        try {
            Files.copy(game, source, StandardCopyOption.REPLACE_EXISTING, NOFOLLOW);
            String request = new JSONObject().put("effectId", UUID.randomUUID().toString())
                    .put("jobId", UUID.randomUUID().toString()).put("attempt", 1)
                    .put("signedPath", source.toString()).put("expectedSha256", expected.sha256)
                    .put("expectedBytes", expected.bytes).put("suggestedName", GAME).toString();
            JSONObject queued = new JSONObject(activity.apkExportHost("publish", request));
            if (!queued.has("ticket")) throw new IOException("SAF_UNAVAILABLE");
            String ticket = queued.getString("ticket");
            while (true) {
                Thread.sleep(250);
                JSONObject reply = new JSONObject(activity.apkExportHostPoll(ticket));
                String state = reply.getString("status");
                if ("done".equals(state)) return;
                if (!"pending".equals(state)) throw new IOException(reply.optString("code", "SAF_WRITE_FAILED"));
            }
        } finally {
            Files.deleteIfExists(source);
        }
    }
}
