package com.aimeta.gamegen.opencode;

import android.content.Context;
import android.util.JsonReader;
import android.util.JsonToken;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStreamReader;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;

/** 单连接 PIE worker 的严格 boot/health 帧层；不把原始回执直接当作成功。 */
public final class OfflineWorkerSession implements AutoCloseable {
    private static final String PROTOCOL = "gg-android-opencode-pie-worker/1";
    private static final int MAX_HEADER = 32768;
    private static final int MAX_BODY = 32 * 1024 * 1024;
    private static final String INVALID = "OPENCODE_IPC_INVALID_REQUEST";
    private static final String MISMATCH = "OPENCODE_IPC_IDENTITY_MISMATCH";
    private static final Set<String> BOOT_KEYS = keys("protocolVersion", "runEpoch", "seq", "type",
            "runtimeBuild", "closureHash", "bundleHash", "payload");
    private static final Set<String> CALL_KEYS = keys("protocolVersion", "runEpoch", "seq", "type",
            "requestId", "bindingHash", "baseGeneration", "baseImageHash", "requestHash", "op",
            "params", "payload");
    private static final Set<String> REPLY_KEYS = keys("protocolVersion", "runEpoch", "seq", "type",
            "requestId", "bindingHash", "baseGeneration", "baseImageHash", "requestHash", "op",
            "ok", "data", "payload");

    private final OfflineWorkerProcess worker;
    private final String epoch;
    private final String runtimeBuild;
    private final String closureHash;
    private final String bundleHash;
    private final String bindingHash;
    private long sequence = 2;

    private OfflineWorkerSession(OfflineWorkerProcess worker, String epoch, String runtimeBuild,
            String closureHash, String bundleHash, String bindingHash) {
        this.worker = worker;
        this.epoch = epoch;
        this.runtimeBuild = runtimeBuild;
        this.closureHash = closureHash;
        this.bundleHash = bundleHash;
        this.bindingHash = bindingHash;
    }

    /** 调用方先核安装行；这里再以实际 CJS 字节完成 boot 和真实健康检查。 */
    public static OfflineWorkerSession start(Context context, String pieHash, String bootstrapHash,
            byte[] bundle, String runtimeBuild, String closureHash, String bindingHash,
            String epoch, long deadlineNanos) throws IOException {
        String bundleHash = digest(bundle);
        OfflineWorkerProcess worker = OfflineWorkerProcess.start(context, pieHash, bootstrapHash, deadlineNanos);
        try {
            OfflineWorkerSession session = new OfflineWorkerSession(worker, epoch, runtimeBuild,
                    closureHash, bundleHash, bindingHash);
            Map<String, Object> payload = new LinkedHashMap<>();
            payload.put("kind", "worker_bundle");
            payload.put("bytes", bundle.length);
            payload.put("sha256", bundleHash);
            Map<String, Object> header = new LinkedHashMap<>();
            header.put("protocolVersion", PROTOCOL);
            header.put("runEpoch", epoch);
            header.put("seq", "1");
            header.put("type", "boot");
            header.put("runtimeBuild", runtimeBuild);
            header.put("closureHash", closureHash);
            header.put("bundleHash", bundleHash);
            header.put("payload", payload);
            byte[] raw = frame(header, bundle);
            Frame reply = parse(worker.exchange(raw, deadlineNanos));
            require(reply.body.length == 0 && BOOT_KEYS.equals(reply.header.keySet())
                    && "bootAck".equals(reply.header.get("type")), INVALID);
            for (String key : Arrays.asList("protocolVersion", "runEpoch", "seq", "runtimeBuild", "closureHash", "bundleHash")) {
                require(Objects.equals(header.get(key), reply.header.get(key)), MISMATCH);
            }
            Map<?, ?> ackPayload = object(reply.header.get("payload"));
            require(ackPayload.size() == 3 && "none".equals(ackPayload.get("kind"))
                    && Long.valueOf(0).equals(ackPayload.get("bytes")) && ackPayload.get("sha256") == null, INVALID);
            session.health(java.util.UUID.randomUUID().toString(), deadlineNanos);
            return session;
        } catch (IOException | RuntimeException error) {
            worker.close();
            if (error instanceof IOException io) throw io;
            throw new IOException(INVALID, error);
        }
    }

    /** 同一连接只允许串行调用；每次失败都关闭 worker，迟到回执不得再使用。 */
    public synchronized Map<String, Object> health(String requestId, long deadlineNanos) throws IOException {
        require(requestId != null && requestId.matches("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"), INVALID);
        Map<String, Object> params = new LinkedHashMap<>();
        Map<String, Object> preimage = new LinkedHashMap<>();
        preimage.put("op", "health");
        preimage.put("bindingHash", bindingHash);
        preimage.put("params", params);
        String requestHash = digest(canonical(preimage).getBytes(StandardCharsets.UTF_8));
        Map<String, Object> payload = new LinkedHashMap<>();
        payload.put("kind", "none");
        payload.put("bytes", 0);
        payload.put("sha256", null);
        Map<String, Object> header = new LinkedHashMap<>();
        header.put("protocolVersion", PROTOCOL);
        header.put("runEpoch", epoch);
        header.put("seq", Long.toString(sequence));
        header.put("type", "call");
        header.put("requestId", requestId);
        header.put("bindingHash", bindingHash);
        header.put("baseGeneration", "0");
        header.put("baseImageHash", null);
        header.put("requestHash", requestHash);
        header.put("op", "health");
        header.put("params", params);
        header.put("payload", payload);
        try {
            Frame reply = parse(worker.exchange(frame(header, new byte[0]), deadlineNanos));
            require(reply.body.length == 0 && REPLY_KEYS.equals(reply.header.keySet())
                    && "reply".equals(reply.header.get("type"))
                    && Boolean.TRUE.equals(reply.header.get("ok")), INVALID);
            for (String key : Arrays.asList("protocolVersion", "runEpoch", "seq", "requestId", "bindingHash",
                    "baseGeneration", "baseImageHash", "requestHash", "op")) {
                require(Objects.equals(header.get(key), reply.header.get(key)), MISMATCH);
            }
            Map<String, Object> data = strings(object(reply.header.get("data")));
            require(data.size() == 4 && Boolean.TRUE.equals(data.get("healthy"))
                    && "1.3.14".equals(data.get("openCodeVersion"))
                    && runtimeBuild.equals(data.get("runtimeBuild"))
                    && "1.4.5".equals(data.get("bunVersion")), MISMATCH);
            Map<?, ?> ackPayload = object(reply.header.get("payload"));
            require(ackPayload.size() == 3 && "none".equals(ackPayload.get("kind"))
                    && Long.valueOf(0).equals(ackPayload.get("bytes")) && ackPayload.get("sha256") == null, INVALID);
            sequence = Math.addExact(sequence, 1);
            return data;
        } catch (IOException | RuntimeException error) {
            close();
            if (error instanceof IOException io) throw io;
            throw new IOException(INVALID, error);
        }
    }

    /** 受控存储事务的通用调用；params 由已授权的本地会话或映像租约构造。 */
    public synchronized WorkerReply call(String op, String requestId, String bindingHash, String stableBinding,
            String baseGeneration, String baseImageHash, Map<String, Object> params, byte[] image,
            long deadlineNanos) throws IOException {
        require(Arrays.asList("initStore", "verifyStore", "createSession", "readSession", "getCreateStatus",
                "persistTurnStart", "persistTurnResult", "inspectTurn").contains(op), INVALID);
        require(requestId != null && requestId.matches("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"), INVALID);
        boolean noImage = "initStore".equals(op);
        require(noImage == (image.length == 0) && noImage == ("0".equals(baseGeneration))
                && noImage == (baseImageHash == null), INVALID);
        if (!noImage) require(baseGeneration != null && baseGeneration.matches("[1-9][0-9]{0,18}")
                && baseImageHash != null && baseImageHash.matches("sha256:[0-9a-f]{64}") && image.length >= 512, INVALID);
        Object requestHash;
        if ("createSession".equals(op)) {
            require(stableBinding != null, INVALID);
            requestHash = digest(canonical(Arrays.asList(stableBinding, requestId,
                    params.get("localSessionId"))).getBytes(StandardCharsets.UTF_8));
        } else {
            Map<String, Object> preimage = new LinkedHashMap<>();
            preimage.put("op", op);
            preimage.put("bindingHash", bindingHash);
            preimage.put("params", params);
            requestHash = digest(canonical(preimage).getBytes(StandardCharsets.UTF_8));
        }
        Map<String, Object> payload = new LinkedHashMap<>();
        if (noImage) {
            payload.put("kind", "none");
            payload.put("bytes", 0);
            payload.put("sha256", null);
        } else {
            payload.put("kind", "sqlite_image");
            payload.put("bytes", image.length);
            payload.put("sha256", baseImageHash);
        }
        Map<String, Object> header = new LinkedHashMap<>();
        header.put("protocolVersion", PROTOCOL);
        header.put("runEpoch", epoch);
        header.put("seq", Long.toString(sequence));
        header.put("type", "call");
        header.put("requestId", requestId);
        header.put("bindingHash", bindingHash);
        header.put("baseGeneration", baseGeneration);
        header.put("baseImageHash", baseImageHash);
        header.put("requestHash", requestHash);
        header.put("op", op);
        header.put("params", params);
        header.put("payload", payload);
        try {
            Frame reply = parse(worker.exchange(frame(header, image), deadlineNanos));
            require(REPLY_KEYS.equals(reply.header.keySet())
                    && "reply".equals(reply.header.get("type")), INVALID);
            for (String key : Arrays.asList("protocolVersion", "runEpoch", "seq", "requestId", "bindingHash",
                    "baseGeneration", "baseImageHash", "requestHash", "op")) {
                require(Objects.equals(header.get(key), reply.header.get(key)), MISMATCH);
            }
            if (!Boolean.TRUE.equals(reply.header.get("ok"))) {
                Map<?, ?> error = object(reply.header.get("error"));
                throw new IOException(String.valueOf(error.get("code")));
            }
            sequence = Math.addExact(sequence, 1);
            return new WorkerReply(strings(object(reply.header.get("data"))), reply.body);
        } catch (IOException | RuntimeException error) {
            close();
            if (error instanceof IOException io) throw io;
            throw new IOException(INVALID, error);
        }
    }

    /** 结果写帧携带基础映像和规范结果两段字节；摘要和长度在发送前独立核对。 */
    public synchronized WorkerReply callTurnResult(String requestId, String bindingHash, String stableBinding,
            String baseGeneration, String baseImageHash, Map<String, Object> params, byte[] image,
            byte[] resultSuffix, String resultHash, long deadlineNanos) throws IOException {
        require(requestId != null && requestId.matches("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"), INVALID);
        require(baseGeneration != null && baseGeneration.matches("[1-9][0-9]{0,18}")
                && baseImageHash != null && baseImageHash.matches("sha256:[0-9a-f]{64}")
                && image.length >= 512 && resultSuffix.length > 0 && resultSuffix.length <= 262144
                && resultHash != null && resultHash.matches("sha256:[0-9a-f]{64}"), INVALID);
        Map<String, Object> preimage = new LinkedHashMap<>();
        preimage.put("op", "persistTurnResult");
        preimage.put("bindingHash", bindingHash);
        preimage.put("params", params);
        String requestHash = digest(canonical(preimage).getBytes(StandardCharsets.UTF_8));
        byte[] body = new byte[image.length + resultSuffix.length];
        System.arraycopy(image, 0, body, 0, image.length);
        System.arraycopy(resultSuffix, 0, body, image.length, resultSuffix.length);
        Map<String, Object> payload = new LinkedHashMap<>();
        payload.put("kind", "turn_result_image");
        payload.put("bytes", body.length);
        payload.put("sha256", digest(body));
        payload.put("imageBytes", image.length);
        payload.put("imageSha256", baseImageHash);
        payload.put("resultSha256", resultHash);
        Map<String, Object> header = new LinkedHashMap<>();
        header.put("protocolVersion", PROTOCOL);
        header.put("runEpoch", epoch);
        header.put("seq", Long.toString(sequence));
        header.put("type", "call");
        header.put("requestId", requestId);
        header.put("bindingHash", bindingHash);
        header.put("baseGeneration", baseGeneration);
        header.put("baseImageHash", baseImageHash);
        header.put("requestHash", requestHash);
        header.put("op", "persistTurnResult");
        header.put("params", params);
        header.put("payload", payload);
        try {
            Frame reply = parse(worker.exchange(frame(header, body), deadlineNanos));
            require(REPLY_KEYS.equals(reply.header.keySet()) && "reply".equals(reply.header.get("type")), INVALID);
            for (String key : Arrays.asList("protocolVersion", "runEpoch", "seq", "requestId", "bindingHash",
                    "baseGeneration", "baseImageHash", "requestHash", "op")) {
                require(Objects.equals(header.get(key), reply.header.get(key)), MISMATCH);
            }
            if (!Boolean.TRUE.equals(reply.header.get("ok"))) {
                Map<?, ?> error = object(reply.header.get("error"));
                throw new IOException(String.valueOf(error.get("code")));
            }
            sequence = Math.addExact(sequence, 1);
            return new WorkerReply(strings(object(reply.header.get("data"))), reply.body);
        } catch (IOException | RuntimeException error) {
            close();
            if (error instanceof IOException io) throw io;
            throw new IOException(INVALID, error);
        }
    }

    public static final class WorkerReply {
        public final Map<String, Object> data;
        public final byte[] body;
        WorkerReply(Map<String, Object> data, byte[] body) { this.data = data; this.body = body; }
    }

    private static byte[] frame(Map<String, Object> header, byte[] body) throws IOException {
        byte[] raw;
        try {
            raw = canonical(header).getBytes(StandardCharsets.UTF_8);
        } catch (RuntimeException error) {
            throw new IOException(INVALID, error);
        }
        if (raw.length == 0 || raw.length > MAX_HEADER || body.length > MAX_BODY) throw new IOException(INVALID);
        return ByteBuffer.allocate(8 + raw.length + body.length).order(ByteOrder.LITTLE_ENDIAN)
                .putInt(raw.length).putInt(body.length).put(raw).put(body).array();
    }

    private static Frame parse(byte[] raw) throws IOException {
        if (raw == null || raw.length < 8) throw new IOException(INVALID);
        ByteBuffer prefix = ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN);
        int head = prefix.getInt(), body = prefix.getInt();
        if (head <= 0 || head > MAX_HEADER || body < 0 || body > MAX_BODY || raw.length != 8L + head + body) {
            throw new IOException(INVALID);
        }
        byte[] headerBytes = Arrays.copyOfRange(raw, 8, 8 + head);
        Map<String, Object> header = readObject(headerBytes);
        byte[] bodyBytes = Arrays.copyOfRange(raw, 8 + head, raw.length);
        Map<?, ?> payload = object(header.get("payload"));
        String kind = String.valueOf(payload.get("kind"));
        if ("turn_result_image".equals(kind)) {
            if (payload.size() != 6 || !(payload.get("bytes") instanceof Long bytes)
                    || bytes.intValue() != body || !(payload.get("imageBytes") instanceof Long imageBytes)
                    || imageBytes < 512 || imageBytes > 8 * 1024 * 1024
                    || imageBytes.intValue() >= body
                    || !digest(bodyBytes).equals(payload.get("sha256"))
                    || !digest(Arrays.copyOfRange(bodyBytes, 0, imageBytes.intValue())).equals(payload.get("imageSha256"))
                    || !digest(Arrays.copyOfRange(bodyBytes, imageBytes.intValue(), body)).equals(payload.get("resultSha256"))) {
                throw new IOException(MISMATCH);
            }
        } else if (payload.size() != 3 || !(payload.get("bytes") instanceof Long bytes)
                || bytes.intValue() != body
                || ("none".equals(kind)
                    ? body != 0 || payload.get("sha256") != null
                    : !digest(bodyBytes).equals(payload.get("sha256")))) {
            throw new IOException(MISMATCH);
        }
        return new Frame(header, bodyBytes);
    }

    public static Map<String, Object> readObject(byte[] raw) throws IOException {
        try (JsonReader reader = new JsonReader(new InputStreamReader(new ByteArrayInputStream(raw), StandardCharsets.UTF_8))) {
            reader.setLenient(false);
            Object value = readValue(reader, 0);
            if (reader.peek() != JsonToken.END_DOCUMENT || !(value instanceof Map<?, ?>)) throw new IOException(INVALID);
            Map<String, Object> result = new LinkedHashMap<>();
            for (Map.Entry<?, ?> entry : ((Map<?, ?>) value).entrySet()) {
                if (!(entry.getKey() instanceof String key)) throw new IOException(INVALID);
                result.put(key, entry.getValue());
            }
            return result;
        } catch (IOException | RuntimeException error) {
            if (error instanceof IOException io) throw io;
            throw new IOException(INVALID, error);
        }
    }

    public static List<Object> readArray(byte[] raw) throws IOException {
        try (JsonReader reader = new JsonReader(new InputStreamReader(new ByteArrayInputStream(raw), StandardCharsets.UTF_8))) {
            reader.setLenient(false);
            Object value = readValue(reader, 0);
            if (reader.peek() != JsonToken.END_DOCUMENT || !(value instanceof List<?>)) throw new IOException(INVALID);
            List<Object> result = new ArrayList<>();
            for (Object item : (List<?>) value) result.add(item);
            return result;
        } catch (IOException | RuntimeException error) {
            if (error instanceof IOException io) throw io;
            throw new IOException(INVALID, error);
        }
    }

    private static Object readValue(JsonReader reader, int depth) throws IOException {
        if (depth > 32) throw new IOException(INVALID);
        return switch (reader.peek()) {
            case BEGIN_OBJECT -> {
                Map<String, Object> object = new LinkedHashMap<>();
                Set<String> names = new HashSet<>();
                reader.beginObject();
                while (reader.hasNext()) {
                    String name = reader.nextName();
                    if (!names.add(name)) throw new IOException(INVALID);
                    object.put(name, readValue(reader, depth + 1));
                }
                reader.endObject();
                yield object;
            }
            case BEGIN_ARRAY -> {
                List<Object> array = new ArrayList<>();
                reader.beginArray();
                while (reader.hasNext()) array.add(readValue(reader, depth + 1));
                reader.endArray();
                yield array;
            }
            case STRING -> reader.nextString();
            case NUMBER -> {
                String number = reader.nextString();
                if (!number.matches("0|[1-9][0-9]{0,18}")) throw new IOException(INVALID);
                yield Long.parseLong(number);
            }
            case BOOLEAN -> reader.nextBoolean();
            case NULL -> { reader.nextNull(); yield null; }
            default -> throw new IOException(INVALID);
        };
    }

    /** 与 worker 的 gg-json-v1 一致：键按 ASCII 升序、数组保序、无多余空格。 */
    public static String canonical(Object value) {
        StringBuilder out = new StringBuilder();
        writeCanonical(value, out);
        return out.toString();
    }

    private static void writeCanonical(Object value, StringBuilder out) {
        if (value == null) { out.append("null"); return; }
        if (value instanceof String text) { quote(text, out); return; }
        if (value instanceof Boolean || value instanceof Long || value instanceof Integer) { out.append(value); return; }
        if (value instanceof Map<?, ?> map) {
            String[] names = map.keySet().stream().map(Object::toString).toArray(String[]::new);
            Arrays.sort(names);
            out.append('{');
            for (int i = 0; i < names.length; i++) {
                if (i > 0) out.append(',');
                quote(names[i], out).append(':');
                writeCanonical(map.get(names[i]), out);
            }
            out.append('}');
            return;
        }
        if (value instanceof List<?> array) {
            out.append('[');
            for (int i = 0; i < array.size(); i++) {
                if (i > 0) out.append(',');
                writeCanonical(array.get(i), out);
            }
            out.append(']');
            return;
        }
        throw new IllegalArgumentException("不支持的 JSON 值");
    }

    private static StringBuilder quote(String value, StringBuilder out) {
        out.append('"');
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            switch (c) {
                case '"' -> out.append("\\\"");
                case '\\' -> out.append("\\\\");
                case '\b' -> out.append("\\b");
                case '\f' -> out.append("\\f");
                case '\n' -> out.append("\\n");
                case '\r' -> out.append("\\r");
                case '\t' -> out.append("\\t");
                default -> {
                    if (c < 0x20) out.append(String.format("\\u%04x", (int) c));
                    else out.append(c);
                }
            }
        }
        return out.append('"');
    }

    public static String digest(byte[] raw) throws IOException {
        try {
            byte[] hash = MessageDigest.getInstance("SHA-256").digest(raw);
            StringBuilder out = new StringBuilder("sha256:");
            for (byte b : hash) out.append(String.format("%02x", b & 0xff));
            return out.toString();
        } catch (NoSuchAlgorithmException error) {
            throw new IOException("OPENCODE_IPC_UNAVAILABLE", error);
        }
    }

    private static Set<String> keys(String... names) {
        return Collections.unmodifiableSet(new HashSet<>(Arrays.asList(names)));
    }

    private static Map<?, ?> object(Object value) throws IOException {
        if (!(value instanceof Map<?, ?> map)) throw new IOException(INVALID);
        return map;
    }

    private static Map<String, Object> strings(Map<?, ?> value) throws IOException {
        Map<String, Object> result = new LinkedHashMap<>();
        for (Map.Entry<?, ?> entry : value.entrySet()) {
            if (!(entry.getKey() instanceof String key)) throw new IOException(INVALID);
            result.put(key, entry.getValue());
        }
        return result;
    }

    private static void require(boolean condition, String code) throws IOException {
        if (!condition) throw new IOException(code);
    }

    @Override public void close() { worker.close(); }

    private record Frame(Map<String, Object> header, byte[] body) {}
}
