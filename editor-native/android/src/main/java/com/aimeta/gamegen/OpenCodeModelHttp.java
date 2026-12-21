package com.aimeta.gamegen;

import android.os.Looper;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.MalformedURLException;
import java.net.Proxy;
import java.net.SocketTimeoutException;
import java.net.URI;
import java.net.URISyntaxException;
import java.net.URL;
import java.util.concurrent.atomic.AtomicReference;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Android 编辑器宿主侧受管 HTTPS 一次调用工具（纯传输层）。
 *
 * <p>模型、endpointHash、授权范围、预算与请求摘要均由上层 Rust 在调用前验证；
 * 本类不做任何业务语义校验，只负责一次受管 HTTPS POST 传输并返回原始响应字节。</p>
 *
 * <p>安全边界（全部在本类内强制）：
 * <ul>
 *   <li>仅接受 HTTPS 绝对地址，路径必须以 /chat/completions 结尾；
 *       禁止 userinfo、query、fragment、点段路径与任何转义控制字符；</li>
 *   <li>不跟随重定向、显式禁用代理、不自动重试，一次调用即断开；</li>
 *   <li>令牌可空；非空时仅允许可打印且无空白的 ASCII，以 Bearer 头发送；</li>
 *   <li>请求体与响应原始字节上限均为 1MiB；响应必须为 application/json 且 2xx；禁压缩；</li>
 *   <li>总超时 1..300000ms，覆盖 DNS/连接/写入/读取全程；后台单任务加硬截止，
 *       超时主动断开；主线程调用一律拒绝；</li>
 *   <li>使用平台默认 TLS 校验，不替换证书与主机名校验器；</li>
 *   <li>不写日志、不使用缓存、不落任何持久文件；</li>
 *   <li>失败只以固定失败代码（见公开常量）作为 IOException 消息抛出，
 *       绝不透传响应正文、异常细节或机密。</li>
 * </ul></p>
 *
 * <p>依赖宿主应用 manifest 中的 INTERNET 权限；本类不修改 manifest。</p>
 */
public final class OpenCodeModelHttp {

    /** 请求体上限：1MiB。 */
    private static final int MAX_BODY_BYTES = 1 << 20;

    /** 响应原始字节上限：1MiB。 */
    private static final int MAX_RESPONSE_BYTES = 1 << 20;

    /** 总超时下限：1ms。 */
    private static final int MIN_TIMEOUT_MS = 1;

    /** 总超时上限：300000ms（5 分钟）。 */
    private static final int MAX_TIMEOUT_MS = 300000;

    /** 超时主动断开后等待后台线程退出的宽限期。 */
    private static final int ABORT_GRACE_MS = 1000;

    /** 响应读取分块大小。 */
    private static final int READ_CHUNK_BYTES = 16384;

    /** 唯一允许的业务路径后缀（大小写敏感）。 */
    private static final String REQUIRED_PATH_SUFFIX = "/chat/completions";

    /** 后台工作线程固定名称，不含任何会话信息。 */
    private static final String WORKER_THREAD_NAME = "OpenCodeModelHttp-worker";

    // ---- 固定失败代码：仅以 IOException 消息形式对外，不携带正文、异常细节或机密 ----

    /** 在 Android 主线程调用，已拒绝。 */
    public static final String E_MAIN_THREAD = "E_MAIN_THREAD";

    /** endpoint 为空、非 HTTPS、路径不符或含 userinfo/query/fragment/控制字符等。 */
    public static final String E_PARAM_ENDPOINT = "E_PARAM_ENDPOINT";

    /** apiKey 非空但含非可打印 ASCII 或空白字符。 */
    public static final String E_PARAM_API_KEY = "E_PARAM_API_KEY";

    /** approvedBody 为 null。 */
    public static final String E_PARAM_BODY = "E_PARAM_BODY";

    /** approvedBody 超过 1MiB。 */
    public static final String E_BODY_TOO_LARGE = "E_BODY_TOO_LARGE";

    /** timeoutMs 不在 1..300000ms 范围。 */
    public static final String E_PARAM_TIMEOUT = "E_PARAM_TIMEOUT";

    /** 连接、TLS 握手或读写阶段的网络错误（细节不透传）。 */
    public static final String E_NETWORK = "E_NETWORK";

    /** 硬截止超时，已主动断开底层连接。 */
    public static final String E_TIMEOUT = "E_TIMEOUT";

    /** 上游返回非 2xx 状态（含 3xx，因不跟随重定向）。 */
    public static final String E_NON_2XX = "E_NON_2XX";

    /** 响应 Content-Type 不是 application/json。 */
    public static final String E_BAD_CONTENT_TYPE = "E_BAD_CONTENT_TYPE";

    /** 响应携带非 identity 的 Content-Encoding，拒绝压缩响应。 */
    public static final String E_COMPRESSED = "E_COMPRESSED";

    /** 响应原始字节超过 1MiB。 */
    public static final String E_RESPONSE_TOO_LARGE = "E_RESPONSE_TOO_LARGE";

    /** 响应流中断或实际字节数与声明长度不符，视为截断。 */
    public static final String E_TRUNCATED = "E_TRUNCATED";

    /** 仅静态工具，禁止实例化。 */
    private OpenCodeModelHttp() {
    }

    /**
     * 唯一入口：执行一次受管 HTTPS POST，返回原始响应字节。
     *
     * @param endpoint     HTTPS 绝对地址，路径必须以 /chat/completions 结尾
     * @param apiKey       Bearer 令牌；可为 null 或空串（此时不发送 Authorization 头）
     * @param approvedBody 上层已审批的请求体字节，不得超过 1MiB
     * @param timeoutMs    总超时，1..300000ms，覆盖 DNS/连接/写入/读取全程
     * @return 原始 HTTP 响应字节（未解析、未解压）
     * @throws IOException 消息恒为本类公开的固定失败代码之一
     */
    public static byte[] post(String endpoint, String apiKey, byte[] approvedBody, int timeoutMs)
            throws IOException {
        // 主线程硬拒绝：网络 I/O 及其阻塞等待一律不允许发生在主线程
        if (Looper.myLooper() != null) {
            throw new IOException(E_MAIN_THREAD);
        }
        if (timeoutMs < MIN_TIMEOUT_MS || timeoutMs > MAX_TIMEOUT_MS) {
            throw new IOException(E_PARAM_TIMEOUT);
        }
        if (approvedBody == null) {
            throw new IOException(E_PARAM_BODY);
        }
        if (approvedBody.length > MAX_BODY_BYTES) {
            throw new IOException(E_BODY_TOO_LARGE);
        }
        // 参数侧校验在调用线程完成，不合格请求绝不进入网络阶段
        final String bearerToken = normalizeApiKey(apiKey);
        final URL url = parseAndValidateEndpoint(endpoint);

        // 后台单任务的共享状态：连接引用供超时主动断开；结果与错误至多写入其一
        final AtomicBoolean aborted = new AtomicBoolean(false);
        final AtomicReference<HttpURLConnection> connRef = new AtomicReference<>();
        final byte[][] resultRef = new byte[1][];
        final String[] errorRef = new String[1];

        Thread worker = new Thread(() -> {
            HttpURLConnection conn = null;
            try {
                conn = openConnection(url, bearerToken, timeoutMs);
                connRef.set(conn);
                if (aborted.get()) {
                    // 硬截止已在等待方触发：立即放弃本次交换
                    throw new TransportFailure(E_TIMEOUT);
                }
                sendRequestBody(conn, approvedBody);
                resultRef[0] = readResponse(conn, aborted);
            } catch (TransportFailure failure) {
                errorRef[0] = failure.code;
            } catch (SocketTimeoutException e) {
                errorRef[0] = E_TIMEOUT;
            } catch (IOException e) {
                errorRef[0] = E_NETWORK;
            } catch (RuntimeException e) {
                errorRef[0] = E_NETWORK;
            } finally {
                // 一次调用即断开，不留持久连接
                disconnectQuietly(connRef.get());
            }
        }, WORKER_THREAD_NAME);
        worker.setDaemon(true);

        // 硬截止：从启动前一刻起算，覆盖 DNS、连接、写入与读取全程
        long deadlineNanos = System.nanoTime() + timeoutMs * 1_000_000L;
        worker.start();
        try {
            awaitWorker(worker, deadlineNanos);
        } catch (TransportFailure interrupted) {
            // 等待被中断：视同硬截止，先主动断开再对外报超时
            abortWorker(aborted, connRef, worker);
        }
        if (worker.isAlive()) {
            // 硬截止到达：超时主动断开
            abortWorker(aborted, connRef, worker);
        }
        if (errorRef[0] != null) {
            throw new IOException(errorRef[0]);
        }
        if (resultRef[0] == null) {
            // 线程已结束却既无结果也无错误：按内部网络错误处理
            throw new IOException(E_NETWORK);
        }
        return resultRef[0];
    }

    /** 在硬截止前等待后台线程结束；调用方被中断视同超时中止。 */
    private static void awaitWorker(Thread worker, long deadlineNanos) throws IOException {
        long remainingNanos = deadlineNanos - System.nanoTime();
        if (remainingNanos <= 0) {
            return;
        }
        long millis = remainingNanos / 1_000_000L;
        int nanos = (int) (remainingNanos % 1_000_000L);
        if (millis == 0L && nanos == 0) {
            // join(0,0) 语义为无限等待，必须避免
            nanos = 1;
        }
        try {
            worker.join(millis, nanos);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            throw new TransportFailure(E_TIMEOUT);
        }
    }

    /** 超时/中断中止：置中止标记、断开底层连接、中断线程，并给宽限期收尾。 */
    private static void abortWorker(AtomicBoolean aborted, AtomicReference<HttpURLConnection> connRef,
            Thread worker) throws IOException {
        aborted.set(true);
        disconnectQuietly(connRef.get());
        worker.interrupt();
        awaitWorker(worker, System.nanoTime() + ABORT_GRACE_MS * 1_000_000L);
        throw new TransportFailure(E_TIMEOUT);
    }

    /** 打开连接并固定请求头；TLS 使用平台默认校验，不替换证书与主机名校验器。 */
    private static HttpURLConnection openConnection(URL url, String bearerToken, int timeoutMs)
            throws IOException {
        HttpURLConnection conn;
        try {
            // 显式 NO_PROXY：直连目标主机，不使用任何系统或环境代理
            conn = (HttpURLConnection) url.openConnection(Proxy.NO_PROXY);
        } catch (ClassCastException e) {
            // 端点校验已限定 https，此处仅为兜底
            throw new TransportFailure(E_PARAM_ENDPOINT);
        } catch (IOException e) {
            throw new TransportFailure(E_NETWORK);
        }
        conn.setRequestMethod("POST");
        conn.setDoOutput(true);
        conn.setDoInput(true);
        // 不跟随重定向：任何 3xx 都按非 2xx 拒绝
        conn.setInstanceFollowRedirects(false);
        // 禁用响应缓存，配合"不写日志/不落文件"约束
        conn.setUseCaches(false);
        // 内层连接/读超时为第二道防线；总硬截止由调用线程统一把关
        conn.setConnectTimeout(timeoutMs);
        conn.setReadTimeout(timeoutMs);
        conn.setRequestProperty("Content-Type", "application/json");
        conn.setRequestProperty("Accept", "application/json");
        // 禁压缩：显式声明 identity，并对非 identity 的响应直接拒绝
        conn.setRequestProperty("Accept-Encoding", "identity");
        // 一次调用即断开
        conn.setRequestProperty("Connection", "close");
        if (bearerToken != null) {
            conn.setRequestProperty("Authorization", "Bearer " + bearerToken);
        }
        return conn;
    }

    /** 定长流式写出请求体；绝不重试，失败即终止本次调用。 */
    private static void sendRequestBody(HttpURLConnection conn, byte[] body) throws IOException {
        // 定长流式模式：避免实现内部对请求体的整体缓冲
        conn.setFixedLengthStreamingMode(body.length);
        try (OutputStream out = conn.getOutputStream()) {
            out.write(body);
            out.flush();
        }
        // 写出阶段的异常由后台任务统一归类为 E_NETWORK/E_TIMEOUT，此处不重试
    }

    /** 校验状态与响应头，并限额读取原始响应体。 */
    private static byte[] readResponse(HttpURLConnection conn, AtomicBoolean aborted)
            throws IOException {
        int status;
        try {
            status = conn.getResponseCode();
        } catch (SocketTimeoutException e) {
            throw new TransportFailure(E_TIMEOUT);
        } catch (IOException e) {
            // 含 DNS 失败、TLS 校验失败、连接被拒等，细节一律不透传
            throw new TransportFailure(E_NETWORK);
        }
        if (status < 200 || status > 299) {
            // 非 2xx：仅关闭错误流，绝不读取或透传正文
            closeQuietly(conn.getErrorStream());
            throw new TransportFailure(E_NON_2XX);
        }
        String contentType = conn.getContentType();
        if (contentType == null
                || !"application/json".equalsIgnoreCase(contentType.split(";", 2)[0].trim())) {
            throw new TransportFailure(E_BAD_CONTENT_TYPE);
        }
        String contentEncoding = conn.getContentEncoding();
        if (contentEncoding != null && !contentEncoding.trim().isEmpty()
                && !contentEncoding.trim().equalsIgnoreCase("identity")) {
            throw new TransportFailure(E_COMPRESSED);
        }
        int declaredLength = conn.getContentLength();
        if (declaredLength > MAX_RESPONSE_BYTES) {
            throw new TransportFailure(E_RESPONSE_TOO_LARGE);
        }
        InputStream in;
        try {
            in = conn.getInputStream();
        } catch (SocketTimeoutException e) {
            throw new TransportFailure(E_TIMEOUT);
        } catch (IOException e) {
            throw new TransportFailure(E_NETWORK);
        }
        ByteArrayOutputStream buffer = new ByteArrayOutputStream();
        byte[] chunk = new byte[READ_CHUNK_BYTES];
        long total = 0L;
        try {
            int n;
            while ((n = in.read(chunk)) != -1) {
                if (aborted.get()) {
                    // 硬截止已触发：尽快退出读取循环，等待方负责对外报超时
                    throw new TransportFailure(E_TIMEOUT);
                }
                if (n <= 0) {
                    continue;
                }
                total += n;
                if (total > MAX_RESPONSE_BYTES) {
                    throw new TransportFailure(E_RESPONSE_TOO_LARGE);
                }
                buffer.write(chunk, 0, n);
            }
        } catch (IOException e) {
            // 中止标记触发的失败原样保留；其余读取中断一律视为响应截断
            if (e instanceof TransportFailure) {
                throw (TransportFailure) e;
            }
            throw new TransportFailure(E_TRUNCATED);
        } finally {
            closeQuietly(in);
        }
        if (declaredLength >= 0 && total != declaredLength) {
            // 实读字节数与 Content-Length 不符：响应被截断
            throw new TransportFailure(E_TRUNCATED);
        }
        return buffer.toByteArray();
    }

    /** 令牌规则：可空；非空时仅允许可打印且无空白的 ASCII（0x21..0x7E）。 */
    private static String normalizeApiKey(String apiKey) throws IOException {
        if (apiKey == null || apiKey.isEmpty()) {
            // 令牌可空：不发送 Authorization 头
            return null;
        }
        for (int i = 0; i < apiKey.length(); i++) {
            char c = apiKey.charAt(i);
            if (c < 0x21 || c > 0x7E) {
                throw new TransportFailure(E_PARAM_API_KEY);
            }
        }
        return apiKey;
    }

    /** 端点白名单：仅 HTTPS 绝对地址 + chat/completions 路径，无 userinfo/query/fragment/转义控制字符。 */
    private static URL parseAndValidateEndpoint(String endpoint) throws IOException {
        if (endpoint == null || endpoint.isEmpty()) {
            throw new TransportFailure(E_PARAM_ENDPOINT);
        }
        // 原始字符扫描：拒绝空白、控制字符、反斜杠与危险转义序列
        for (int i = 0; i < endpoint.length(); i++) {
            char c = endpoint.charAt(i);
            if (c <= 0x20 || c == 0x7F || c == '\\') {
                throw new TransportFailure(E_PARAM_ENDPOINT);
            }
            if (c == '%') {
                // 转义序列必须完整；解码值不得为控制字符、空白或 '/?#.'，防路径走私
                if (i + 2 >= endpoint.length()) {
                    throw new TransportFailure(E_PARAM_ENDPOINT);
                }
                int hi = hexValue(endpoint.charAt(i + 1));
                int lo = hexValue(endpoint.charAt(i + 2));
                if (hi < 0 || lo < 0) {
                    throw new TransportFailure(E_PARAM_ENDPOINT);
                }
                int decoded = (hi << 4) | lo;
                if (decoded <= 0x20 || decoded == 0x7F
                        || decoded == '/' || decoded == '?' || decoded == '#' || decoded == '.') {
                    throw new TransportFailure(E_PARAM_ENDPOINT);
                }
            }
        }
        URI uri;
        try {
            uri = new URI(endpoint);
        } catch (URISyntaxException e) {
            throw new TransportFailure(E_PARAM_ENDPOINT);
        }
        if (!"https".equalsIgnoreCase(uri.getScheme())) {
            throw new TransportFailure(E_PARAM_ENDPOINT);
        }
        // 禁 userinfo（内嵌凭据）、query 与 fragment
        if (uri.getRawUserInfo() != null || uri.getRawQuery() != null
                || uri.getRawFragment() != null) {
            throw new TransportFailure(E_PARAM_ENDPOINT);
        }
        String host = uri.getHost();
        if (host == null || host.isEmpty() || !isPlainHostCharset(host)) {
            throw new TransportFailure(E_PARAM_ENDPOINT);
        }
        String path = uri.getRawPath();
        if (path == null || !path.endsWith(REQUIRED_PATH_SUFFIX)) {
            throw new TransportFailure(E_PARAM_ENDPOINT);
        }
        // 拒绝点段与空段：防目录穿越与双斜杠歧义
        String[] segments = path.split("/");
        for (int i = 1; i < segments.length; i++) {
            String segment = segments[i];
            if (segment.isEmpty() || segment.equals(".") || segment.equals("..")) {
                throw new TransportFailure(E_PARAM_ENDPOINT);
            }
        }
        try {
            return uri.toURL();
        } catch (MalformedURLException | IllegalArgumentException e) {
            throw new TransportFailure(E_PARAM_ENDPOINT);
        }
    }

    /** 主机名白名单字符：ASCII 字母/数字/点/连字符/下划线；拒绝 IDN 与 IPv6 字面量等歧义形态。 */
    private static boolean isPlainHostCharset(String host) {
        for (int i = 0; i < host.length(); i++) {
            char c = host.charAt(i);
            boolean ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
                    || (c >= '0' && c <= '9') || c == '.' || c == '-' || c == '_';
            if (!ok) {
                return false;
            }
        }
        return true;
    }

    /** 十六进制字符转数值；非法字符返回 -1。 */
    private static int hexValue(char c) {
        if (c >= '0' && c <= '9') {
            return c - '0';
        }
        if (c >= 'a' && c <= 'f') {
            return c - 'a' + 10;
        }
        if (c >= 'A' && c <= 'F') {
            return c - 'A' + 10;
        }
        return -1;
    }

    /** 静默关闭流：失败被吞掉，本类不写任何日志。 */
    private static void closeQuietly(InputStream stream) {
        if (stream == null) {
            return;
        }
        try {
            stream.close();
        } catch (IOException ignored) {
            // 主动忽略：关闭失败不构成新错误
        }
    }

    /** 静默断开连接：用于超时中止与收尾，不抛出、不记录。 */
    private static void disconnectQuietly(HttpURLConnection conn) {
        if (conn == null) {
            return;
        }
        try {
            conn.disconnect();
        } catch (RuntimeException ignored) {
            // 主动忽略：断开失败不构成新错误
        }
    }

    /** 内部失败载体：只携带固定代码，对外仍以普通 IOException 呈现。 */
    private static final class TransportFailure extends IOException {
        private static final long serialVersionUID = 1L;

        final String code;

        TransportFailure(String code) {
            super(code);
            this.code = code;
        }
    }
}
