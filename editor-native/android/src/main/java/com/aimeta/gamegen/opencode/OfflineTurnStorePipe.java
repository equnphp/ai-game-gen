package com.aimeta.gamegen.opencode;

import android.os.ParcelFileDescriptor;
import android.os.RemoteException;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.system.StructPollfd;

import com.aimeta.gamegen.opencode.store.v1.IOpenCodeImageStore;

import java.io.FileDescriptor;
import java.io.IOException;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;

/** 轮次管道沿用短调用的绝对截止时间。只接收只读管道，不把可定位文件误作映像。 */
final class OfflineTurnStorePipe {
    private static final String INVALID = "OPENCODE_IPC_INVALID_REQUEST";
    private static final String TIMEOUT = "OPENCODE_IPC_TIMEOUT";
    private static final String UNAVAILABLE = "OPENCODE_IPC_UNAVAILABLE";

    private OfflineTurnStorePipe() {}

    // FD 由来源调用者持有并关闭。额外读取一个字节，确保等到 EOF 且无尾随内容。
    static byte[] read(ParcelFileDescriptor input, int count, long deadline) throws IOException {
        // SQLite 的 512 字节下限由各自映像入口检查，此处还传递较短的受管模型结果。
        if (input == null || count < 1 || count > 8 * 1024 * 1024) throw new IOException(INVALID);
        try {
            FileDescriptor fd = input.getFileDescriptor();
            int flags = Os.fcntlInt(fd, OsConstants.F_GETFL, 0);
            if (!OsConstants.S_ISFIFO(Os.fstat(fd).st_mode)
                    || (flags & OsConstants.O_ACCMODE) != OsConstants.O_RDONLY) throw new IOException(INVALID);
            Os.fcntlInt(fd, OsConstants.F_SETFL, flags | OsConstants.O_NONBLOCK);
            byte[] data = new byte[count];
            byte[] extra = new byte[1];
            int offset = 0;
            while (true) {
                ready(fd, OsConstants.POLLIN, deadline);
                try {
                    int n = offset == count ? Os.read(fd, extra, 0, 1)
                            : Os.read(fd, data, offset, count - offset);
                    if (n == 0 && offset == count) return data;
                    if (n <= 0 || offset == count) throw new IOException(INVALID);
                    offset += n;
                } catch (ErrnoException error) {
                    if (error.errno != OsConstants.EAGAIN && error.errno != OsConstants.EINTR) throw error;
                }
            }
        } catch (ErrnoException error) {
            throw new IOException(UNAVAILABLE, error);
        }
    }

    private static FutureTask<Void> startPump(ParcelFileDescriptor[] pipe, byte[] bytes, long deadline)
            throws IOException {
        boolean started = false;
        try {
            FutureTask<Void> pump = new FutureTask<>(() -> {
                try (ParcelFileDescriptor write = pipe[1]) {
                    FileDescriptor fd = write.getFileDescriptor();
                    int flags = Os.fcntlInt(fd, OsConstants.F_GETFL, 0);
                    Os.fcntlInt(fd, OsConstants.F_SETFL, flags | OsConstants.O_NONBLOCK);
                    int offset = 0;
                    while (offset < bytes.length) {
                        ready(fd, OsConstants.POLLOUT, deadline);
                        try {
                            int n = Os.write(fd, bytes, offset, Math.min(65536, bytes.length - offset));
                            if (n <= 0) throw new IOException(UNAVAILABLE);
                            offset += n;
                        } catch (ErrnoException error) {
                            if (error.errno != OsConstants.EAGAIN && error.errno != OsConstants.EINTR) throw error;
                        }
                    }
                }
                return null;
            });
            Thread writer = new Thread(pump, "GameGenTurnImagePipe");
            writer.setDaemon(true);
            writer.start();
            started = true;
            return pump;
        } finally {
            if (!started) {
                try { pipe[1].close(); } finally { pipe[0].close(); }
            }
        }
    }

    /** 消息页读端随 AIDL 回复移交，消费者断连或停止读取时写端也受原始截止约束。 */
    static ParcelFileDescriptor openPage(byte[] bytes, long deadline) throws IOException {
        ParcelFileDescriptor[] pipe = ParcelFileDescriptor.createPipe();
        startPump(pipe, bytes, deadline);
        return pipe[0];
    }

    /** 本地读端在 Binder 调用返回时一定关闭。即便远端仍持有副本，写线程也受同一时限约束。 */
    static byte[] publish(IOpenCodeImageStore callback, byte[] envelope, byte[] image, long deadline)
            throws IOException, RemoteException {
        ParcelFileDescriptor[] pipe = ParcelFileDescriptor.createPipe();
        FutureTask<Void> pump = startPump(pipe, image, deadline);
        try {
            byte[] reply;
            try (ParcelFileDescriptor read = pipe[0]) {
                reply = callback.publish(envelope, read);
            }
            pump.get(Math.max(0L, deadline - System.nanoTime()), TimeUnit.NANOSECONDS);
            return reply;
        } catch (ExecutionException error) {
            if (error.getCause() instanceof IOException io) throw io;
            throw new IOException(UNAVAILABLE, error);
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            throw new IOException(UNAVAILABLE, error);
        } catch (TimeoutException error) {
            throw new IOException(TIMEOUT, error);
        }
    }

    private static void ready(FileDescriptor fd, int event, long deadline) throws IOException, ErrnoException {
        StructPollfd poll = new StructPollfd();
        poll.fd = fd;
        poll.events = (short) event;
        while (true) {
            long remaining = deadline - System.nanoTime();
            if (remaining <= 0 || Thread.currentThread().isInterrupted()) throw new IOException(TIMEOUT);
            if (Os.poll(new StructPollfd[]{poll}, (int) Math.max(1, TimeUnit.NANOSECONDS.toMillis(remaining))) == 0) continue;
            if ((poll.revents & (OsConstants.POLLERR | OsConstants.POLLNVAL)) != 0) throw new IOException(UNAVAILABLE);
            // POLLHUP 可能和最后一批字节同时出现，读端仍须完成原始字节及 EOF 核对。
            if ((poll.revents & (event | OsConstants.POLLHUP)) != 0) return;
        }
    }
}
