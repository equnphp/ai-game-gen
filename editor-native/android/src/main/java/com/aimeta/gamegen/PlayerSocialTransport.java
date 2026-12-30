package com.aimeta.gamegen;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.CookieHandler;
import java.net.Proxy;
import java.net.URI;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;
import javax.net.ssl.HttpsURLConnection;

/** 后台线程上的单次社交请求；身份和响应内容不进入日志或持久存储。 */
public final class PlayerSocialTransport {
    private static final int MAX_BYTES = 65536;
    private static final int TIMEOUT_MS = 15000;
    private static final String FAILED = "{\"ok\":false,\"code\":\"SOCIAL_TRANSPORT_FAILED\"}";

    private PlayerSocialTransport() {}

    /** 使用系统信任链和域名校验；任何本机传输失败均返回固定错误。 */
    public static String post(String endpoint, String token, String body) {
        HttpsURLConnection connection = null;
        try {
            if (endpoint == null || endpoint.length() > 2048 || token == null || body == null
                    || !token.matches("[A-Za-z0-9_-]{22,128}")) {
                return FAILED;
            }
            URI uri = new URI(endpoint);
            if (!"https".equalsIgnoreCase(uri.getScheme()) || uri.getHost() == null
                    || uri.getHost().isEmpty() || uri.getRawUserInfo() != null
                    || uri.getRawQuery() != null || uri.getRawFragment() != null
                    || !"/v1/social".equals(uri.getRawPath())
                    || uri.getPort() == 0 || uri.getPort() > 65535
                    || uri.getRawAuthority() == null || uri.getRawAuthority().endsWith(":")) {
                return FAILED;
            }
            ByteBuffer encoded = StandardCharsets.UTF_8.newEncoder()
                    .onMalformedInput(CodingErrorAction.REPORT)
                    .onUnmappableCharacter(CodingErrorAction.REPORT)
                    .encode(CharBuffer.wrap(body));
            if (!encoded.hasRemaining() || encoded.remaining() > MAX_BYTES) {
                return FAILED;
            }
            byte[] request = new byte[encoded.remaining()];
            encoded.get(request);

            // URLConnection 可能读取进程全局 Cookie；存在处理器时拒绝，绝不清改其他模块的全局状态。
            if (CookieHandler.getDefault() != null) {
                return FAILED;
            }
            connection = (HttpsURLConnection) uri.toURL().openConnection(Proxy.NO_PROXY);
            connection.setInstanceFollowRedirects(false);
            connection.setUseCaches(false);
            connection.setConnectTimeout(TIMEOUT_MS);
            connection.setReadTimeout(TIMEOUT_MS);
            connection.setRequestMethod("POST");
            connection.setDoOutput(true);
            connection.setRequestProperty("Authorization", "Bearer " + token);
            connection.setRequestProperty("Content-Type", "application/json; charset=utf-8");
            connection.setRequestProperty("Accept", "application/json");
            connection.setRequestProperty("Accept-Encoding", "identity");
            connection.setRequestProperty("Connection", "close");
            // 固定长度流禁止自动重定向和认证重试；401 由服务端错误回执处理。
            connection.setFixedLengthStreamingMode(request.length);
            try (OutputStream output = connection.getOutputStream()) {
                output.write(request);
            }
            int status = connection.getResponseCode();
            if (status != 200 && (status < 400 || status > 499)) {
                return FAILED;
            }
            long length = connection.getContentLengthLong();
            if (length > MAX_BYTES) {
                return FAILED;
            }
            InputStream stream = status == 200 ? connection.getInputStream() : connection.getErrorStream();
            if (stream == null) {
                return FAILED;
            }
            byte[] response;
            try (InputStream input = stream; ByteArrayOutputStream bytes = new ByteArrayOutputStream()) {
                byte[] buffer = new byte[4096];
                int count;
                while ((count = input.read(buffer)) != -1) {
                    if (count > MAX_BYTES - bytes.size()) {
                        return FAILED;
                    }
                    bytes.write(buffer, 0, count);
                }
                response = bytes.toByteArray();
            }
            if (response.length == 0) {
                return FAILED;
            }
            return decode(response);
        } catch (Exception ignored) {
            return FAILED;
        } finally {
            if (connection != null) {
                connection.disconnect();
            }
        }
    }

    private static String decode(byte[] bytes) throws CharacterCodingException {
        return StandardCharsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT)
                .decode(ByteBuffer.wrap(bytes)).toString();
    }
}
