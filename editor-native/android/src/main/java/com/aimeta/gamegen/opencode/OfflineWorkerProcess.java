package com.aimeta.gamegen.opencode;

import android.content.Context;
import android.os.Looper;

import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.Semaphore;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.regex.Pattern;

/**
 * 隔离 Service 的私有进程传输。只启动经过同代安装行核对的固定 PIE 与启动脚本。
 * 这里处理进程与帧边界，协议调用方仍须逐帧核对 JSON、摘要、会话和作用域。
 */
public final class OfflineWorkerProcess implements AutoCloseable {
    private static final String RUNTIME_FILENAME = "libgg_opencode_bun.so";
    private static final String BOOTSTRAP_ASSET = "opencode/bootstrap.cjs";
    private static final int MAX_BOOTSTRAP = 64 * 1024;
    private static final int MAX_RUNTIME = 256 * 1024 * 1024;
    private static final int MAX_HEADER = 32768;
    private static final int MAX_OUTPUT_BODY = 8 * 1024 * 1024;
    private static final int MAX_INPUT_BODY = 32 * 1024 * 1024;
    private static final int CHUNK_BYTES = 8192;
    private static final Pattern SHA256 = Pattern.compile("sha256:[0-9a-f]{64}");
    private static final String INVALID = "OPENCODE_IPC_INVALID_REQUEST";
    private static final String MISMATCH = "OPENCODE_IPC_IDENTITY_MISMATCH";
    private static final String UNAVAILABLE = "OPENCODE_IPC_UNAVAILABLE";
    private static final String TIMEOUT = "OPENCODE_IPC_TIMEOUT";
    private static final String BUSY = "OPENCODE_IPC_BUSY";
    // 全进程限制冷启动与围绕失联进程的重试，正常与只读复验通道可分别取得进程。
    private static final Semaphore WORKERS = new Semaphore(8);
    private static final ScheduledThreadPoolExecutor WATCHDOG =
            new ScheduledThreadPoolExecutor(1, runnable -> daemon("GameGenOpenCodeWatchdog", runnable));

    static {
        WATCHDOG.setRemoveOnCancelPolicy(true);
    }

    private final Process process;
    private final AtomicBoolean busy = new AtomicBoolean();
    private final AtomicBoolean closed = new AtomicBoolean();

    private OfflineWorkerProcess(Process process) {
        this.process = process;
    }

    /** 身份参数来自同一已核安装行。调用开始到启动均占用调用方的单调截止。 */
    public static OfflineWorkerProcess start(Context context, String pieHash, String bootstrapHash,
            long deadlineNanos) throws IOException {
        rejectUiThread();
        remaining(deadlineNanos);
        if (!validDigest(pieHash) || !validDigest(bootstrapHash)) throw new IOException(INVALID);
        if (!WORKERS.tryAcquire()) throw new IOException(BUSY);
        Process child = null;
        try {
            Path root = Paths.get(context.getApplicationInfo().nativeLibraryDir).toRealPath();
            Path executable = root.resolve(RUNTIME_FILENAME);
            if (!Files.isRegularFile(executable, LinkOption.NOFOLLOW_LINKS)) throw new IOException(MISMATCH);
            try (InputStream source = Files.newInputStream(executable, LinkOption.NOFOLLOW_LINKS)) {
                verifyDigest(source, pieHash, MAX_RUNTIME, deadlineNanos, null);
            }
            var script = new java.io.ByteArrayOutputStream();
            try (InputStream source = context.getAssets().open(BOOTSTRAP_ASSET)) {
                verifyDigest(source, bootstrapHash, MAX_BOOTSTRAP, deadlineNanos, script);
            }
            byte[] source = script.toByteArray();
            for (byte value : source) if (value == 0) throw new IOException(INVALID);
            // 仅接收可原样传给进程的 UTF-8，非法序列不会被替换后执行。
            String bootstrap = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(source)).toString();
            remaining(deadlineNanos);
            var command = new ProcessBuilder(executable.toString(), "--no-env-file", "--eval", bootstrap)
                    .directory(root.toFile());
            command.environment().clear();
            child = command.start();
            remaining(deadlineNanos);
            var worker = new OfflineWorkerProcess(child);
            Process owned = child;
            daemon("GameGenOpenCodeStderr", () -> drainStderr(owned)).start();
            return worker;
        } catch (IOException | RuntimeException error) {
            if (child == null) {
                WORKERS.release();
            } else {
                retire(child);
            }
            if (error instanceof IOException io
                    && (MISMATCH.equals(io.getMessage()) || INVALID.equals(io.getMessage())
                    || TIMEOUT.equals(io.getMessage()))) {
                throw io;
            }
            throw new IOException(UNAVAILABLE);
        }
    }

    /** 请求帧在调用结束前由上层独占；超时撤销整个 worker，任何迟到回执均失效。 */
    public byte[] exchange(byte[] request, long deadlineNanos) throws IOException {
        rejectUiThread();
        if (request == null || request.length < 9 || request.length > 8 + MAX_HEADER + MAX_INPUT_BODY) {
            throw new IOException(INVALID);
        }
        ByteBuffer prefix = ByteBuffer.wrap(request).order(ByteOrder.LITTLE_ENDIAN);
        int headBytes = prefix.getInt();
        int bodyBytes = prefix.getInt();
        if (headBytes <= 0 || headBytes > MAX_HEADER || bodyBytes < 0 || bodyBytes > MAX_INPUT_BODY
                || request.length != 8 + headBytes + bodyBytes) throw new IOException(INVALID);
        if (closed.get()) throw new IOException(UNAVAILABLE);
        if (!busy.compareAndSet(false, true)) throw new IOException(BUSY);
        try {
            // 在送信前并行读回包；watchdog 不占用正等同步 I/O 的调用线程。
            long wait = remaining(deadlineNanos);
            var read = new FutureTask<>(() -> readFrame(process.getInputStream()));
            var timer = WATCHDOG.schedule(this::close, wait, TimeUnit.NANOSECONDS);
            try {
                daemon("GameGenOpenCodeStdout", read).start();
                OutputStream input = process.getOutputStream();
                input.write(request);
                input.flush();
                byte[] reply = read.get(remaining(deadlineNanos), TimeUnit.NANOSECONDS);
                remaining(deadlineNanos);
                if (closed.get()) throw new IOException(UNAVAILABLE);
                return reply;
            } finally {
                timer.cancel(false);
            }
        } catch (TimeoutException error) {
            close();
            throw new IOException(TIMEOUT);
        } catch (InterruptedException error) {
            close();
            Thread.currentThread().interrupt();
            throw new IOException(UNAVAILABLE);
        } catch (ExecutionException | IOException | RuntimeException error) {
            close();
            if (deadlineNanos - System.nanoTime() <= 0) throw new IOException(TIMEOUT);
            throw new IOException(UNAVAILABLE);
        } finally {
            busy.set(false);
        }
    }

    @Override public void close() {
        if (closed.compareAndSet(false, true)) retire(process);
    }

    private static void retire(Process process) {
        // 撤权由 closed 完成；通知 OS 和收回句柄交独立线程，避免堵住其它 worker 的 watchdog。
        daemon("GameGenOpenCodeReaper", () -> {
            process.destroyForcibly();
            try {
                process.waitFor();
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
                return;
            }
            closeQuietly(process.getOutputStream());
            closeQuietly(process.getInputStream());
            closeQuietly(process.getErrorStream());
            WORKERS.release();
        }).start();
    }

    private static byte[] readFrame(InputStream output) throws IOException {
        byte[] prefix = new byte[8];
        readFully(output, prefix, 0, prefix.length);
        ByteBuffer lengths = ByteBuffer.wrap(prefix).order(ByteOrder.LITTLE_ENDIAN);
        int head = lengths.getInt(), body = lengths.getInt();
        if (head <= 0 || head > MAX_HEADER || body < 0 || body > MAX_OUTPUT_BODY) {
            throw new IOException(INVALID);
        }
        byte[] bytes = new byte[8 + head + body];
        System.arraycopy(prefix, 0, bytes, 0, prefix.length);
        readFully(output, bytes, 8, head + body);
        return bytes;
    }

    private static void readFully(InputStream input, byte[] bytes, int offset, int length) throws IOException {
        int end = offset + length;
        while (offset < end) {
            int read = input.read(bytes, offset, Math.min(CHUNK_BYTES, end - offset));
            if (read <= 0) throw new EOFException(UNAVAILABLE);
            offset += read;
        }
    }

    private static void verifyDigest(InputStream stream, String expected, int limit, long deadline,
            OutputStream copy) throws IOException {
        MessageDigest hash;
        try {
            hash = MessageDigest.getInstance("SHA-256");
        } catch (NoSuchAlgorithmException error) {
            throw new IOException(UNAVAILABLE);
        }
        byte[] buffer = new byte[CHUNK_BYTES];
        int bytes = 0;
        for (int count; (count = stream.read(buffer)) > 0;) {
            remaining(deadline);
            bytes += count;
            if (bytes > limit) throw new IOException(MISMATCH);
            hash.update(buffer, 0, count);
            if (copy != null) copy.write(buffer, 0, count);
        }
        byte[] value = hash.digest();
        StringBuilder message = new StringBuilder("sha256:");
        for (byte b : value) {
            message.append(Character.forDigit((b >>> 4) & 15, 16));
            message.append(Character.forDigit(b & 15, 16));
        }
        if (bytes == 0 || !expected.contentEquals(message)) throw new IOException(MISMATCH);
    }

    private static boolean validDigest(String value) {
        return value != null && SHA256.matcher(value).matches();
    }

    private static void drainStderr(Process child) {
        try (InputStream error = child.getErrorStream()) {
            byte[] bytes = new byte[CHUNK_BYTES];
            // 原始诊断可能含项目标识或正文，持续排空，仅向上层报告稳定错误代号。
            while (error.read(bytes) > 0) {}
        } catch (IOException ignored) {
            // 进程退出时错误流关闭。
        }
    }

    private static Thread daemon(String name, Runnable work) {
        var thread = new Thread(work, name);
        thread.setDaemon(true);
        return thread;
    }

    private static void closeQuietly(java.io.Closeable stream) {
        try {
            stream.close();
        } catch (IOException ignored) {
            // 子进程可能已先关闭自己的端点。
        }
    }

    private static long remaining(long deadline) throws IOException {
        long wait = deadline - System.nanoTime();
        if (wait <= 0) throw new IOException(TIMEOUT);
        return wait;
    }

    private static void rejectUiThread() throws IOException {
        if (Looper.myLooper() == Looper.getMainLooper()) throw new IOException(INVALID);
    }
}
