package com.aimeta.gamegen;

import android.content.Context;
import android.util.JsonReader;
import android.util.JsonToken;
import com.aimeta.gamegen.signer.AndroidApkSigner;
import com.aimeta.gamegen.signer.ApkV2Signer;
import org.json.JSONObject;

import java.io.BufferedOutputStream;
import java.io.ByteArrayInputStream;
import java.io.FilterOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.StringReader;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.security.DigestOutputStream;
import java.security.DigestInputStream;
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
    private static volatile String worldStatus = "idle";
    private static volatile ApkV2Signer.Evidence worldProof;
    private static volatile ApkV2Signer.Evidence proof;
    private static final int LIMIT = 256 * 1024 * 1024;
    private static final int LEVEL_LIMIT = 1024 * 1024;
    private static final String GAME = "game.apk";
    private static final String LEVEL = "assets/fps-level.json";
    private static final String WORLD_LEVEL = "assets/gamegen/world/world.json";
    private static final String[] LIBS = {"libgamegen_editor_native.so", "libc++_shared.so"};
    private static final LinkOption NOFOLLOW = LinkOption.NOFOLLOW_LINKS;

    private FpsApkExport() {}

    // build 由“创建或使用本机开发身份并签名”的明确操作触发。poll 不会发起签名或选目录。
    static synchronized String invoke(GameGenActivity activity, String command) {
        boolean world = command.startsWith("world");
        String action = world ? command.substring(5).toLowerCase(Locale.ROOT) : command;
        String current = world ? worldStatus : status;
        if ("poll".equals(action) || "busy".equals(current)) return current;
        boolean save = "save".equals(action);
        if (!save && !"build".equals(action)) return "error:FPS_COMMAND";
        ApkV2Signer.Evidence expected = world ? worldProof : proof;
        if (save && expected == null) return "error:FPS_NO_BUILD";
        Context context = activity.getApplicationContext();
        if (world) worldStatus = "busy"; else status = "busy";
        IO.execute(() -> {
            String result;
            try {
                Path root = context.getFilesDir().toPath().resolve(world ? "world-export" : "fps-export");
                if (!Files.isDirectory(root, NOFOLLOW)) throw new IOException("FPS_STORAGE");
                if (save) {
                    saveDocument(activity, root.resolve(GAME), expected);
                    result = "saved";
                } else {
                    ApkV2Signer.Evidence built = build(context, root, world);
                    if (world) worldProof = built; else proof = built;
                    result = "done";
                }
            } catch (Exception error) {
                String code = error.getMessage();
                result = "error:" + (code != null && code.matches("(FPS|APK|SAF|SIGNING)_[A-Z0-9_]+")
                        ? code : "FPS_BUILD_FAILED");
            }
            if (world) worldStatus = result; else status = result;
        });
        return "busy";
    }

    private static byte[] readLevel(Path file, boolean world) throws Exception {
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
        if ("gg-world-player/1".equals(data.optString("format"))
                || "gg-world-player/2".equals(data.optString("format"))) {
            if (!world) throw new IOException("FPS_LEVEL_INVALID");
            if (level.length > 4096) throw new IOException("FPS_LEVEL_SIZE");
            verifyWorldBytes(StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(level)).toString());
            return level;
        }
        if (world) throw new IOException("FPS_LEVEL_INVALID");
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

    // 流式读取可拒绝重复键和类型强制转换；contentHash 的实值由 Rust 复验。
    private static String worldString(JsonReader reader) throws IOException {
        if (reader.peek() != JsonToken.STRING) throw new IOException("FPS_LEVEL_INVALID");
        return reader.nextString();
    }

    private static long worldInteger(JsonReader reader, long min, long max) throws IOException {
        if (reader.peek() != JsonToken.NUMBER) throw new IOException("FPS_LEVEL_INVALID");
        String raw = reader.nextString();
        if (!raw.matches("-?(0|[1-9][0-9]*)")) throw new IOException("FPS_LEVEL_INVALID");
        try {
            long value = Long.parseLong(raw);
            if (value < min || value > max) throw new IOException("FPS_LEVEL_INVALID");
            return value;
        } catch (NumberFormatException e) {
            throw new IOException("FPS_LEVEL_INVALID");
        }
    }

    // /2 天气是封闭对象；风向单独允许负整数，不放宽其他字段范围。
    private static void readWorldWeather(JsonReader reader) throws IOException {
        Set<String> seen = new HashSet<>();
        if (reader.peek() != JsonToken.BEGIN_OBJECT) throw new IOException("FPS_LEVEL_INVALID");
        reader.beginObject();
        while (reader.hasNext()) {
            String key = reader.nextName();
            if (!seen.add(key)) throw new IOException("FPS_LEVEL_INVALID");
            switch (key) {
                case "lightning":
                    if (reader.peek() != JsonToken.BOOLEAN) throw new IOException("FPS_LEVEL_INVALID");
                    reader.nextBoolean();
                    break;
                case "mode": worldInteger(reader, 0, 6); break;
                case "period": worldInteger(reader, 15, 300); break;
                case "strength": worldInteger(reader, 0, 100); break;
                case "wind": worldInteger(reader, -100, 100); break;
                default: throw new IOException("FPS_LEVEL_INVALID");
            }
        }
        reader.endObject();
        if (seen.size() != 5) throw new IOException("FPS_LEVEL_INVALID");
    }

    private static boolean readWorld(JsonReader reader) throws IOException {
        Set<String> seen = new HashSet<>();
        reader.beginObject();
        while (reader.hasNext()) {
            String key = reader.nextName();
            if (!seen.add(key)) throw new IOException("FPS_LEVEL_INVALID");
            switch (key) {
                case "name":
                    String name = worldString(reader);
                    if (name.codePointCount(0, name.length()) < 1 || name.codePointCount(0, name.length()) > 80)
                        throw new IOException("FPS_LEVEL_INVALID");
                    for (int i = 0; i < name.length();) {
                        int cp = name.codePointAt(i);
                        if (Character.isISOControl(cp) || (cp >= 0xd800 && cp <= 0xdfff)) throw new IOException("FPS_LEVEL_INVALID");
                        if ((i == 0 || i + Character.charCount(cp) == name.length()) &&
                                (Character.isWhitespace(cp) || Character.isSpaceChar(cp))) throw new IOException("FPS_LEVEL_INVALID");
                        i += Character.charCount(cp);
                    }
                    break;
                case "view":
                    String view = worldString(reader);
                    if (!("2d".equals(view) || "2.5d".equals(view) || "3d".equals(view)))
                        throw new IOException("FPS_LEVEL_INVALID");
                    break;
                case "seed": worldInteger(reader, 0, 4294967295L); break;
                case "radius": worldInteger(reader, 16, 512); break;
                case "goal": worldInteger(reader, 1, 128); break;
                case "weather": readWorldWeather(reader); break;
                default: throw new IOException("FPS_LEVEL_INVALID");
            }
        }
        reader.endObject();
        if (seen.size() != (seen.contains("weather") ? 6 : 5)) throw new IOException("FPS_LEVEL_INVALID");
        return seen.contains("weather");
    }

    private static void validateWorld(String input) throws IOException {
        Set<String> seen = new HashSet<>();
        String format = null;
        boolean hasWeather = false;
        try (JsonReader reader = new JsonReader(new StringReader(input))) {
            reader.setLenient(false);
            reader.beginObject();
            while (reader.hasNext()) {
                String key = reader.nextName();
                if (!seen.add(key)) throw new IOException("FPS_LEVEL_INVALID");
                switch (key) {
                    case "format":
                        format = worldString(reader);
                        if (!"gg-world-player/1".equals(format) && !"gg-world-player/2".equals(format))
                            throw new IOException("FPS_LEVEL_INVALID");
                        break;
                    case "mode":
                        if (!"explore".equals(worldString(reader))) throw new IOException("FPS_LEVEL_INVALID");
                        break;
                    case "snapshot": case "contentHash":
                        if (!worldString(reader).matches("sha256:[a-f0-9]{64}")) throw new IOException("FPS_LEVEL_INVALID");
                        break;
                    case "locale": worldInteger(reader, 0, 6); break;
                    case "world": hasWeather = readWorld(reader); break;
                    default: throw new IOException("FPS_LEVEL_INVALID");
                }
            }
            reader.endObject();
            if (seen.size() != 6 || reader.peek() != JsonToken.END_DOCUMENT
                    || hasWeather != "gg-world-player/2".equals(format))
                throw new IOException("FPS_LEVEL_INVALID");
        }
    }
    // 规范键顺序固定；字符串只允许转义引号与反斜线。
    private static String worldQuote(String value) {
        return "\"" + value.replace("\\", "\\\\").replace("\"", "\\\"") + "\"";
    }

    private static void verifyWorldBytes(String input) throws Exception {
        validateWorld(input);
        JSONObject root = new JSONObject(input), w = root.getJSONObject("world");
        String format = worldQuote(root.getString("format"));
        String weather = "";
        if (w.has("weather")) {
            JSONObject settings = w.getJSONObject("weather");
            // 与导出原件相同的键序和数值形式参与快照与内容摘要。
            weather = ",\"weather\":{\"lightning\":" + settings.getBoolean("lightning")
                    + ",\"mode\":" + settings.getLong("mode") + ",\"period\":" + settings.getLong("period")
                    + ",\"strength\":" + settings.getLong("strength") + ",\"wind\":" + settings.getLong("wind") + "}";
        }
        String world = "{\"goal\":" + w.getLong("goal") + ",\"name\":" + worldQuote(w.getString("name"))
                + ",\"radius\":" + w.getLong("radius") + ",\"seed\":" + w.getLong("seed")
                + ",\"view\":" + worldQuote(w.getString("view")) + weather + "}";
        String prefix = "{\"format\":" + format + ",\"mode\":\"explore\",\"world\":" + world + "}";
        String snapshot = hex(MessageDigest.getInstance("SHA-256").digest(prefix.getBytes(StandardCharsets.UTF_8)));
        String preimage = "{\"format\":" + format + ",\"locale\":" + root.getLong("locale")
                + ",\"mode\":\"explore\",\"snapshot\":" + worldQuote(snapshot) + ",\"world\":" + world + "}";
        String content = hex(MessageDigest.getInstance("SHA-256").digest(preimage.getBytes(StandardCharsets.UTF_8)));
        String full = "{\"contentHash\":" + worldQuote(content) + ",\"format\":" + format + ",\"locale\":"
                + root.getLong("locale") + ",\"mode\":\"explore\",\"snapshot\":" + worldQuote(snapshot) + ",\"world\":" + world + "}";
        if (!snapshot.equals(root.getString("snapshot")) || !content.equals(root.getString("contentHash")) || !full.equals(input))
            throw new IOException("FPS_LEVEL_INVALID");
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

    private static ApkV2Signer.Evidence build(Context context, Path root, boolean world) throws Exception {
        byte[] level = readLevel(root.resolve("level.json"), world);
        Path slot = Files.createTempDirectory(root, world ? ".world-" : ".fps-");
        Path unsigned = slot.resolve("unsigned.apk"), signed = slot.resolve("signed.apk");
        try {
            String hash = assemble(context, unsigned, level, world);
            AndroidApkSigner signer = identity(context);
            byte[] levelHash = MessageDigest.getInstance("SHA-256").digest(level);
            ApkV2Signer.Evidence result = world ? signer.signWorldDevelopment(context, slot, hash, levelHash)
                    : signer.signFpsDevelopment(context, slot, hash, levelHash);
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

    // 只对世界包要求同代材料；摘要为空、格式不正确或原模板变化时不得进入签名。
    private static void verifyWorldTemplate(Context context, byte[] buffer) throws Exception {
        if (BuildConfig.WORLD_TEMPLATE_SHA256 == null || BuildConfig.WORLD_NATIVE_SHA256 == null
                || !BuildConfig.WORLD_TEMPLATE_SHA256.matches("[a-f0-9]{64}")
                || !BuildConfig.WORLD_NATIVE_SHA256.matches("[a-f0-9]{64}")) {
            throw new IOException("FPS_WORLD_BINDING_MISSING");
        }
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        long size = 0;
        try (InputStream source = context.getAssets().open("world-template.apk")) {
            for (int n; (n = source.read(buffer)) != -1;) {
                size += n;
                if (size > LIMIT) throw new IOException("FPS_TEMPLATE_INVALID");
                digest.update(buffer, 0, n);
            }
        }
        if (size == 0 || !hex(digest.digest()).equals("sha256:" + BuildConfig.WORLD_TEMPLATE_SHA256)) {
            throw new IOException("FPS_TEMPLATE_MISMATCH");
        }
    }

    private static String assemble(Context context, Path unsigned, byte[] level, boolean world) throws Exception {
        String levelPath = world ? WORLD_LEVEL : LEVEL;
        MessageDigest sha = MessageDigest.getInstance("SHA-256");
        byte[] buffer = new byte[64 * 1024];
        if (world) verifyWorldTemplate(context, buffer);
        MessageDigest templateHash = world ? MessageDigest.getInstance("SHA-256") : null;
        Set<String> names = new HashSet<>();
        try (Position output = new Position(new DigestOutputStream(new BufferedOutputStream(
                     Files.newOutputStream(unsigned, StandardOpenOption.CREATE_NEW, NOFOLLOW)), sha));
             ZipOutputStream zip = new ZipOutputStream(output);
             InputStream templateRaw = context.getAssets().open(world ? "world-template.apk" : "fps-template.apk");
             InputStream templateBytes = world ? new DigestInputStream(templateRaw, templateHash) : templateRaw;
             ZipInputStream template = new ZipInputStream(templateBytes)) {
            // 模板由 assemble.py --template 生成，仅复制运行必需的未签名成员。签名块不属于 ZIP 成员。
            for (ZipEntry item; (item = template.getNextEntry()) != null;) {
                String name = item.getName();
                if (name.startsWith("META-INF/") || (name.equals(LEVEL) || name.equals(WORLD_LEVEL))) continue;
                if (!names.add(name) || names.size() > 8192 || item.getMethod() != ZipEntry.STORED
                        || !name.matches("[A-Za-z0-9_$+.-]+(?:/[A-Za-z0-9_$+.-]+)*")
                        || name.contains("../") || name.startsWith("lib/")) {
                    throw new IOException("FPS_TEMPLATE_INVALID");
                }
                write(zip, output.count, name, template, item.getSize(), item.getCrc(), 4, buffer);
            }
            if (world) {
                // ZIP 读取可能停在目录头；补读原始流尾部，核对实际参与组装的完整模板。
                while (templateBytes.read(buffer) != -1) { }
                if (!hex(templateHash.digest()).equals("sha256:" + BuildConfig.WORLD_TEMPLATE_SHA256))
                    throw new IOException("FPS_TEMPLATE_MISMATCH");
            }
            CRC32 levelCrc = new CRC32();
            levelCrc.update(level);
            write(zip, output.count, levelPath, new ByteArrayInputStream(level), level.length, levelCrc.getValue(), 4, buffer);
            Path libs = new java.io.File(context.getApplicationInfo().nativeLibraryDir).toPath();
            for (String name : LIBS) {
                Path lib = libs.resolve(name);
                if (!Files.isRegularFile(lib, NOFOLLOW)) throw new IOException("FPS_LIBRARY_MISSING");
                long size = Files.size(lib);
                if (size <= 0 || size > LIMIT - output.count) throw new IOException("APK_SIZE_LIMIT");
                CRC32 crc = new CRC32();
                boolean worldNative = world && name.equals("libgamegen_editor_native.so");
                MessageDigest firstHash = worldNative ? MessageDigest.getInstance("SHA-256") : null;
                long readBytes = 0;
                try (InputStream source = Files.newInputStream(lib, NOFOLLOW)) {
                    for (int n; (n = source.read(buffer)) != -1;) {
                        crc.update(buffer, 0, n);
                        if (worldNative) {
                            readBytes += n;
                            if (readBytes > size) throw new IOException("FPS_LIBRARY_MISMATCH");
                            firstHash.update(buffer, 0, n);
                        }
                    }
                }
                if (worldNative && (readBytes != size || !hex(firstHash.digest()).equals(
                        "sha256:" + BuildConfig.WORLD_NATIVE_SHA256))) throw new IOException("FPS_LIBRARY_MISMATCH");
                try (InputStream source = Files.newInputStream(lib, NOFOLLOW)) {
                    if (worldNative) {
                        // 写入时再次核对同一字节流，避免 CRC 统计后库变化仍混入签名包。
                        MessageDigest writtenHash = MessageDigest.getInstance("SHA-256");
                        DigestInputStream verified = new DigestInputStream(source, writtenHash);
                        write(zip, output.count, "lib/arm64-v8a/" + name, verified, size, crc.getValue(), 16384, buffer);
                        if (!hex(writtenHash.digest()).equals("sha256:" + BuildConfig.WORLD_NATIVE_SHA256))
                            throw new IOException("FPS_LIBRARY_MISMATCH");
                    } else {
                        write(zip, output.count, "lib/arm64-v8a/" + name, source, size, crc.getValue(), 16384, buffer);
                    }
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
