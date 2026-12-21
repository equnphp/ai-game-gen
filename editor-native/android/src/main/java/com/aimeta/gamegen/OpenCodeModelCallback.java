package com.aimeta.gamegen;

import android.os.Binder;
import android.os.IBinder;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import android.os.RemoteException;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.system.StructPollfd;

import com.aimeta.gamegen.opencode.turn.v1.IOpenCodeModelBroker;
import com.aimeta.gamegen.opencode.turn.v1.OpenCodeModelReply;

import java.io.IOException;
import java.util.NoSuchElementException;
import java.util.UUID;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.Future;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.SynchronousQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;

/** 每个受权轮次一个回调，只有 Rust 已登记且仍有效的句柄才能访问宿主的受管模型账本。 */
public final class OpenCodeModelCallback extends IOpenCodeModelBroker.Stub implements AutoCloseable {
    private static final int MAX_ENVELOPE = 32 * 1024;
    private static final int MAX_RESULT = 256 * 1024;
    private static final long TIMEOUT_NANOS = TimeUnit.SECONDS.toNanos(15);
    private static final String INVALID = "OPENCODE_IPC_INVALID_REQUEST";
    private static final String IDENTITY = "OPENCODE_IPC_IDENTITY_MISMATCH";
    private static final String STALE = "OPENCODE_IPC_STALE_EPOCH";
    private static final String UNAVAILABLE = "OPENCODE_IPC_UNAVAILABLE";
    private static final String TIMEOUT = "OPENCODE_IPC_TIMEOUT";
    private static final String BUSY = "OPENCODE_IPC_BUSY";
    private static final int SUBMIT = 1;
    private static final int READ = 2;

    // 读端即使不消费也不能耗尽业务回调的执行额度；两个池都没有无限等待队列。
    private static final ThreadPoolExecutor CALLS = pool("GameGenOpenCodeModel");
    private static final ThreadPoolExecutor WRITERS = pool("GameGenOpenCodeModelPipe");

    private static ThreadPoolExecutor pool(String name) {
        return new ThreadPoolExecutor(0, 4, 30L, TimeUnit.SECONDS, new SynchronousQueue<>(), task -> {
            Thread thread = new Thread(task, name);
            thread.setDaemon(true);
            return thread;
        }, new ThreadPoolExecutor.AbortPolicy());
    }

    private final String handle;
    private final IBinder.DeathRecipient death = this::close;
    private volatile IBinder service;
    private volatile boolean closed;

    public OpenCodeModelCallback(String handle) {
        if (handle == null || handle.length() != 36) throw new IllegalArgumentException(INVALID);
        UUID id = UUID.fromString(handle);
        if (id.version() != 4 || id.variant() != 2 || !id.toString().equals(handle)) {
            throw new IllegalArgumentException(INVALID);
        }
        this.handle = handle;
    }

    /** 传入 connectTurn 已验过的物理远端，必须在把回调交给该远端之前完成。 */
    public synchronized void watchService(IBinder remote) throws RemoteException {
        if (remote == null || remote instanceof Binder) throw new RemoteException(IDENTITY);
        if (closed || nativeLive(handle) != 1) throw new RemoteException(STALE);
        if (service == remote) return;
        if (service != null) throw new RemoteException(IDENTITY);
        try {
            remote.linkToDeath(death, 0);
            service = remote;
            if (!remote.isBinderAlive()) throw new RemoteException(STALE);
        } catch (RemoteException | RuntimeException failed) {
            close();
            throw new RemoteException(STALE);
        }
    }

    @Override public void close() {
        final IBinder old;
        synchronized (this) {
            if (closed) return;
            closed = true;
            old = service;
            service = null;
        }
        try {
            nativeRevoke(handle);
        } finally {
            if (old != null) {
                try { old.unlinkToDeath(death, 0); }
                catch (NoSuchElementException ignored) { /* 已收到死亡通知。 */ }
            }
        }
    }

    private boolean active() {
        IBinder peer = service;
        return !closed && peer != null && peer.isBinderAlive() && nativeLive(handle) == 1;
    }

    @Override public byte[] submitModel(byte[] request) throws RemoteException {
        Response response = invoke(SUBMIT, request, System.nanoTime() + TIMEOUT_NANOS);
        if (response.body.length != 0) throw new RemoteException(INVALID);
        return response.envelope;
    }

    @Override public OpenCodeModelReply readModel(byte[] request) throws RemoteException {
        long deadline = System.nanoTime() + TIMEOUT_NANOS;
        Response response = invoke(READ, request, deadline);
        OpenCodeModelReply reply = new OpenCodeModelReply();
        reply.envelope = response.envelope;
        if (response.body.length > 0) {
            reply.responseBody = createPipe(response.body, deadline);
        }
        return reply;
    }

    private Response invoke(int operation, byte[] request, long deadline) throws RemoteException {
        // 必须在投递后台之前一次性捕获真实 Binder 调用者，不能让宿主线程的身份替代远端。
        int uid = Binder.getCallingUid();
        int pid = Binder.getCallingPid();
        if (uid <= 1000 || pid <= 0 || pid == Process.myPid() || uid == Process.myUid()
                || !Binder.getCallingUserHandle().equals(Process.myUserHandle())) {
            throw new RemoteException(IDENTITY);
        }
        if (request == null || request.length == 0 || request.length > MAX_ENVELOPE) {
            throw new RemoteException(INVALID);
        }
        if (!active()) throw new RemoteException(STALE);
        byte[] raw = request.clone();
        Future<Response> future;
        try {
            future = CALLS.submit(() -> {
                long left = deadline - System.nanoTime();
                if (left <= 0 || closed) return null;
                return nativeInvoke(handle, uid, pid, uid / 100_000, operation, raw, left);
            });
        } catch (RejectedExecutionException full) {
            throw new RemoteException(BUSY);
        }
        try {
            long left = deadline - System.nanoTime();
            if (left <= 0) throw new TimeoutException();
            Response response = future.get(left, TimeUnit.NANOSECONDS);
            if (deadline - System.nanoTime() <= 0) throw new TimeoutException();
            if (!active()) throw new RemoteException(STALE);
            if (response == null || response.envelope == null || response.body == null
                    || response.envelope.length == 0 || response.envelope.length > MAX_ENVELOPE
                    || response.body.length > MAX_RESULT) throw new RemoteException(UNAVAILABLE);
            return response;
        } catch (TimeoutException timeout) {
            // 不重发。已经进入持久 claim 的结果必须经原号回读，不能把超时当成未发送。
            close();
            future.cancel(false);
            throw new RemoteException(TIMEOUT);
        } catch (InterruptedException interrupted) {
            close();
            future.cancel(false);
            Thread.currentThread().interrupt();
            throw new RemoteException(UNAVAILABLE);
        } catch (ExecutionException failed) {
            close();
            throw new RemoteException(UNAVAILABLE);
        }
    }

    /** 使用本次入口的绝对截止；交接前失败时两个描述符都由本端回收。 */
    private ParcelFileDescriptor createPipe(byte[] bytes, long deadline) throws RemoteException {
        if (deadline - System.nanoTime() <= 0) throw new RemoteException(TIMEOUT);
        try {
            ParcelFileDescriptor[] pipe = ParcelFileDescriptor.createPipe();
            boolean handedOff = false;
            try {
                if (!active()) throw new RemoteException(STALE);
                WRITERS.execute(() -> pump(pipe[1], bytes, deadline));
                handedOff = true;
                return pipe[0];
            } finally {
                if (!handedOff) {
                    try { pipe[1].close(); } finally { pipe[0].close(); }
                }
            }
        } catch (RejectedExecutionException full) {
            throw new RemoteException(BUSY);
        } catch (IOException failure) {
            throw new RemoteException(UNAVAILABLE);
        }
    }

    private void pump(ParcelFileDescriptor writer, byte[] bytes, long deadline) {
        try (ParcelFileDescriptor owned = writer) {
            var fd = owned.getFileDescriptor();
            int flags = Os.fcntlInt(fd, OsConstants.F_GETFL, 0);
            Os.fcntlInt(fd, OsConstants.F_SETFL, flags | OsConstants.O_NONBLOCK);
            StructPollfd poll = new StructPollfd();
            poll.fd = fd;
            poll.events = (short) OsConstants.POLLOUT;
            StructPollfd[] fds = {poll};
            for (int offset = 0; offset < bytes.length && active();) {
                long left = deadline - System.nanoTime();
                if (left <= 0) return;
                // 对端一直不读时也定期观察撤权，禁止阻塞写将回调生存期延长到下一代。
                int wait = (int) Math.min(100L, Math.max(1L, TimeUnit.NANOSECONDS.toMillis(left)));
                if (Os.poll(fds, wait) == 0) continue;
                if ((poll.revents & (OsConstants.POLLERR | OsConstants.POLLNVAL | OsConstants.POLLHUP)) != 0
                        || !active() || deadline - System.nanoTime() <= 0) return;
                try {
                    int wrote = Os.write(fd, bytes, offset, Math.min(65536, bytes.length - offset));
                    if (wrote <= 0) return;
                    offset += wrote;
                } catch (ErrnoException error) {
                    if (error.errno != OsConstants.EAGAIN && error.errno != OsConstants.EINTR) return;
                }
            }
        } catch (IOException | ErrnoException ignored) {
            // 读端按声明长度、摘要和真实 EOF 复验。中断仅关闭本端，不重新派发模型。
        }
    }

    private static final class Response {
        final byte[] envelope;
        final byte[] body;

        Response(byte[] envelope, byte[] body) {
            this.envelope = envelope;
            this.body = body;
        }
    }

    private static native Response nativeInvoke(String handle, int uid, int pid, int user,
            int operation, byte[] request, long remainingNanos);
    private static native int nativeLive(String handle);
    private static native void nativeRevoke(String handle);
}
