package com.aimeta.gamegen;

import android.content.Context;
import android.os.Binder;
import android.os.ParcelFileDescriptor;
import android.os.RemoteException;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.system.StructPollfd;

import com.aimeta.gamegen.opencode.store.v1.IOpenCodeImageStore;
import com.aimeta.gamegen.opencode.store.v1.OpenCodeCheckoutReply;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.UUID;
import java.util.concurrent.TimeUnit;

/** 生产宿主的反向 Binder 回调。Java 只捕获本次调用者，授权与存储事务由 Rust 槽线程完成。 */
public final class OpenCodeStoreCallback extends IOpenCodeImageStore.Stub {
    private static final int MAX_ENVELOPE = 32768;
    private static final int MAX_IMAGE = 8 * 1024 * 1024;
    private static final String INVALID = "OPENCODE_IPC_INVALID_REQUEST";
    private static final String UNAVAILABLE = "OPENCODE_IPC_UNAVAILABLE";
    private final String handle;
    private volatile int confirmedPid;

    /** 仅在 Rust 已确认 isolated UID 与一次性 challenge 后登记它的真实进程。 */
    public int confirmedPid() { return confirmedPid; }

    public OpenCodeStoreCallback(String handle) {
        if (handle == null || !UUID.fromString(handle).toString().equals(handle)) {
            throw new IllegalArgumentException(INVALID);
        }
        this.handle = handle;
    }

    @Override public byte[] confirm(byte[] request) throws RemoteException {
        try {
            int uid = Binder.getCallingUid();
            int pid = Binder.getCallingPid();
            if (pid <= 0) throw new IOException(INVALID);
            byte[] reply = nativeConfirm(handle, uid, callingUser(uid), request);
            confirmedPid = pid;
            return reply;
        } catch (IOException error) {
            throw new RemoteException(error.getMessage());
        }
    }

    @Override public OpenCodeCheckoutReply checkout(byte[] request) throws RemoteException {
        try {
            int uid = Binder.getCallingUid();
            return nativeCheckout(handle, uid, callingUser(uid), request);
        } catch (IOException error) {
            throw new RemoteException(error.getMessage());
        }
    }

    @Override public byte[] publish(byte[] request, ParcelFileDescriptor candidate) throws RemoteException {
        // native 成功 detachFd 后再次 close 为空操作；失败路径由 try-with-resources 关闭。
        try (ParcelFileDescriptor owned = candidate) {
            int uid = Binder.getCallingUid();
            return nativePublish(handle, uid, callingUser(uid), request, owned);
        } catch (IOException error) {
            throw new RemoteException(error.getMessage());
        }
    }

    @Override public byte[] release(byte[] request) throws RemoteException {
        try {
            int uid = Binder.getCallingUid();
            return nativeRelease(handle, uid, callingUser(uid), request);
        } catch (IOException error) {
            throw new RemoteException(error.getMessage());
        }
    }

    private static int callingUser(int uid) throws RemoteException {
        if (uid <= 1000) throw new RemoteException("OPENCODE_IPC_IDENTITY_MISMATCH");
        return uid / 100_000;
    }

    /** 从已签 APK assets 读取原始安装行；独立连接仍需向 PackageManager 复核实际安装。 */
    public static byte[] readInstallation(Context context) throws IOException {
        return readBinding(context, "opencode/installation.json");
    }

    /** 模型代独立登记；旧安装可以没有此材料，不能借用基础安装行替代。 */
    public static byte[] readTurnInstallation(Context context) throws IOException {
        return readBinding(context, "gamegen-turn-installation.json");
    }

    private static byte[] readBinding(Context context, String name) throws IOException {
        if (context == null) throw new IOException(INVALID);
        try (InputStream input = context.getAssets().open(name)) {
            ByteArrayOutputStream output = new ByteArrayOutputStream();
            byte[] buffer = new byte[4096];
            for (int count; (count = input.read(buffer)) >= 0; ) {
                if (output.size() + count > MAX_ENVELOPE) throw new IOException("OPENCODE_IPC_LIMIT");
                output.write(buffer, 0, count);
            }
            byte[] bytes = output.toByteArray();
            if (bytes.length == 0) throw new IOException(INVALID);
            return bytes;
        } catch (IOException error) {
            if (error.getMessage() != null && error.getMessage().startsWith("OPENCODE_IPC_")) throw error;
            throw new IOException(UNAVAILABLE, error);
        }
    }

    /** JNI 在 checkout 返回前调用；timeoutMillis 是该次回调的剩余时间，不是新预算。 */
    private static ParcelFileDescriptor createReadPipe(byte[] bytes, int timeoutMillis) throws IOException {
        if (bytes == null || bytes.length == 0 || bytes.length > MAX_IMAGE || timeoutMillis <= 0 || timeoutMillis > 15000) {
            throw new IOException(INVALID);
        }
        try {
            ParcelFileDescriptor[] pipe = ParcelFileDescriptor.createPipe();
            boolean started = false;
            try {
                Thread writer = new Thread(() -> pump(pipe[1], bytes, timeoutMillis), "GameGenOpenCodeHostPipe");
                writer.setDaemon(true);
                writer.start();
                started = true;
            } finally {
                if (!started) {
                    try { pipe[1].close(); } finally { pipe[0].close(); }
                }
            }
            return pipe[0];
        } catch (IOException error) {
            throw new IOException(UNAVAILABLE, error);
        }
    }

    /** 非阻塞有界写泵；消费者退出或超时都会关闭写端，不留下永久阻塞线程。 */
    private static void pump(ParcelFileDescriptor writer, byte[] bytes, int timeoutMillis) {
        long deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(timeoutMillis);
        try (ParcelFileDescriptor owned = writer) {
            var fd = owned.getFileDescriptor();
            int flags = Os.fcntlInt(fd, OsConstants.F_GETFL, 0);
            Os.fcntlInt(fd, OsConstants.F_SETFL, flags | OsConstants.O_NONBLOCK);
            int offset = 0;
            while (offset < bytes.length) {
                long remaining = deadline - System.nanoTime();
                if (remaining <= 0) return;
                StructPollfd poll = new StructPollfd();
                poll.fd = fd;
                poll.events = (short) OsConstants.POLLOUT;
                int ready = Os.poll(new StructPollfd[]{poll}, (int) Math.min(Integer.MAX_VALUE,
                        Math.max(1L, TimeUnit.NANOSECONDS.toMillis(remaining))));
                if (ready == 0) continue;
                if ((poll.revents & (OsConstants.POLLERR | OsConstants.POLLNVAL)) != 0) return;
                try {
                    offset += Os.write(fd, bytes, offset, Math.min(65536, bytes.length - offset));
                } catch (ErrnoException error) {
                    if (error.errno != OsConstants.EAGAIN) return;
                }
            }
        } catch (IOException | ErrnoException ignored) {
            // 消费者失败时只关闭本端，不重试、不覆盖已经稳定的错误码。
        }
    }

    private static native byte[] nativeConfirm(String handle, int callingUid, int callingUser, byte[] request) throws IOException;
    private static native OpenCodeCheckoutReply nativeCheckout(String handle, int callingUid, int callingUser, byte[] request) throws IOException;
    private static native byte[] nativePublish(String handle, int callingUid, int callingUser, byte[] request, ParcelFileDescriptor candidate) throws IOException;
    private static native byte[] nativeRelease(String handle, int callingUid, int callingUser, byte[] request) throws IOException;
}