package com.aimeta.gamegen;

import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.ServiceConnection;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.content.pm.Signature;
import android.content.pm.SigningInfo;
import android.os.Binder;
import android.os.Build;
import android.os.DeadObjectException;
import android.os.IBinder;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.os.PatternMatcher;
import android.os.RemoteException;
import android.util.Log;

import com.aimeta.gamegen.opencode.ipc.v1.IOpenCodeOfflineSession;
import com.aimeta.gamegen.opencode.ipc.v1.OpenCodeReadReply;
import com.aimeta.gamegen.opencode.store.v1.IOpenCodeImageStore;
import com.aimeta.gamegen.opencode.store.v1.IOpenCodeStoreControl;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.NoSuchElementException;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.SynchronousQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.regex.Pattern;

/**
 * OpenCode 离线会话与 store 控制 Binder 传输客户端（仅 Java transport）。预置与独立部署共用，
 * 严禁降级：只绑定调用方显式给出的 packageName + Service 类，连接前与绑定后各
 * 核验一次系统安装快照（uid、当前签名证书、lastUpdateTime、实际安装路径、
 * isolated 标志），并核验已解包的当前 arm64 原生库真实字节摘要。只接受
 * nativeLibraryDir 下的固定文件名（拒绝符号链接与 ".."），不在 APK/split 成员里
 * 猜 ABI 回退（本轮安装必须 extractNativeLibs=true）。API 26/27 无可核证据，
 * 直接拒绝；绝不回退隐式解析、全局服务或回显值。
 *
 * <p>只做传输：不解析报文/nonce/payload，严格校验与消息页管道（只读 FD、真实
 * EOF、单调截止）由 Rust 侧统一完成。非回读方法的 byte[] 原样装 envelope、FD 恒
 * 为 null；readSession 的 FD 原样交付同步调用方。调用方可变 byte[] 在入队前克隆，
 * worker 只读副本。所有失败以 IOException 抛出，消息只含稳定错误代号
 * （OPENCODE_IPC_*）；日志不记录原始请求、路径或凭据。
 *
 * <p>store 控制路线：connectStore 以正式显式 action（BIND_STORE_V1）绑定同一显式
 * 组件，登记核验与 connect 完全一致；新路线任一步失败即整路失败，绝不降级旧
 * action。root 控制 Binder 与 openSession 返回的子会话 Binder 都必须是远端
 * Binder，完整接口描述符逐一精确核对，并各自独立登记死亡通知——任一退役即整
 * 路失效并解绑。每个 client 持有自己的 lifetime Binder 直至 close，供远端监视
 * 本端存活；描述符核验与 openSession 都在有界传输线程上执行，同受连接总截止
 * （15 秒）约束，绝不占用主线程或持有任何锁。
 *
 * <p>并发与生命周期：全部状态由单一 monitor（stateLock）保护，进程内只有一个共享
 * 有界传输线程池（SynchronousQueue + AbortPolicy 上界），挂死时反复重连不会制造
 * 无界 worker；call 与 attach 共用每连接唯一的独占在途槽。close、对端退役
 * （linkToDeath）与回执转移共用同一把锁：超时或退役后绝不接收已放入但未取走的
 * FD，弃置/迟到一律关闭，迟到的 store 回执一律不发布。失效后由上层显式重连，
 * 不自动重放。call/connect 的整体截止自入口起算；SHA 取得跨度与绑定等待是两个
 * 阶段，同受总截止约束。远端等待一律不持任何锁，attach 的 confirm 反调不会死锁。
 */
public final class OpenCodeBinderClient implements AutoCloseable {
    /** 方法编号，对应 IOpenCodeOfflineSession 的五个事务。 */
    public static final int METHOD_HANDSHAKE = 0;
    public static final int METHOD_HEALTH = 1;
    public static final int METHOD_CREATE_SESSION = 2;
    public static final int METHOD_READ_SESSION = 3;
    public static final int METHOD_GET_CREATE_STATUS = 4;

    /** store 控制路线的正式显式 action；只与显式组件搭配使用，失败不回退旧 action。 */
    public static final String ACTION_BIND_STORE_V1 =
            "com.aimeta.gamegen.opencode.action.BIND_STORE_V1";

    /** 合同登记的稳定错误码；IOException.getMessage() 恰为其一。 */
    public static final String ERR_INVALID_REQUEST = "OPENCODE_IPC_INVALID_REQUEST";
    public static final String ERR_IDENTITY_MISMATCH = "OPENCODE_IPC_IDENTITY_MISMATCH";
    public static final String ERR_UNAVAILABLE = "OPENCODE_IPC_UNAVAILABLE";
    public static final String ERR_BUSY = "OPENCODE_IPC_BUSY";
    public static final String ERR_TIMEOUT = "OPENCODE_IPC_TIMEOUT";
    public static final String ERR_NOT_FOUND = "OPENCODE_IPC_NOT_FOUND";

    private static final String LOG_TAG = "OpenCodeBinder";
    /** 包络传输上限；字段及身份由 Rust 侧按冻结合同校验。 */
    private static final int MAX_ENVELOPE_BYTES = 32 * 1024;
    /** 握手/健康等待上限。 */
    private static final int MAX_SHORT_TIMEOUT_MILLIS = 2000;
    /** 其余方法与 connect 的等待上限。 */
    private static final int MAX_CALL_TIMEOUT_MILLIS = 15000;
    /** 进程级传输线程上界：杜绝挂死连接反复重连制造无界 worker。 */
    private static final int MAX_TRANSPORT_THREADS = 8;
    /** 冻结合同的完整描述符：root 控制接口与子会话接口，逐一精确核对。 */
    private static final String STORE_ROOT_DESCRIPTOR =
            "com.aimeta.gamegen.opencode.store.v1.IOpenCodeStoreControl";
    private static final String SESSION_SUB_DESCRIPTOR =
            "com.aimeta.gamegen.opencode.ipc.v1.IOpenCodeOfflineSession";

    private static final Pattern PACKAGE_NAME_PATTERN =
            Pattern.compile("[A-Za-z0-9_]{1,120}(\\.[A-Za-z0-9_]{1,120})*");
    private static final Pattern SERVICE_CLASS_PATTERN =
            Pattern.compile("[A-Za-z0-9_$][A-Za-z0-9_$.]{1,499}");
    /** 固定 .so 文件名（不是路径）：禁止分隔符、隐藏名与 ".."。 */
    private static final Pattern SO_FILENAME_PATTERN =
            Pattern.compile("[A-Za-z0-9][A-Za-z0-9._-]{0,248}\\.so");
    /** 确切 sha256: 小写 64 位十六进制。 */
    private static final Pattern HEX64_PATTERN = Pattern.compile("[0-9a-f]{64}");

    /** 进程级共享传输线程池：超出上界立即拒绝（映射 BUSY），空闲线程 30 秒回收。 */
    private static final ThreadPoolExecutor TRANSPORT = new ThreadPoolExecutor(0,
            MAX_TRANSPORT_THREADS, 30L, TimeUnit.SECONDS, new SynchronousQueue<>(),
            r -> {
                Thread thread = new Thread(r, "OpenCodeBinderTransport");
                thread.setDaemon(true);
                return thread;
            }, new ThreadPoolExecutor.AbortPolicy());

    // 普通 Binder 线程可能正在等待 publish；复验必须有独立线程额度。
    private static final ThreadPoolExecutor VERIFICATION = new ThreadPoolExecutor(0,
            MAX_TRANSPORT_THREADS, 30L, TimeUnit.SECONDS, new SynchronousQueue<>(),
            r -> {
                Thread thread = new Thread(r, "OpenCodeBinderVerify");
                thread.setDaemon(true);
                return thread;
            }, new ThreadPoolExecutor.AbortPolicy());

    private final Context appContext;
    private final String packageName;
    private final ComponentName component;
    /** 是否走 store 控制路线（BIND_STORE_V1）；会话路线行为保持不变。 */
    private final boolean storeMode;
    /** store 模式下本端自有的 lifetime Binder，保持到 close，供远端监视本端存活。 */
    private final Binder lifetime = new Binder();
    /** 单一 monitor：active/binder/session/inFlight/bound 及任务状态全部由它保护。 */
    private final Object stateLock = new Object();
    private final CountDownLatch connectLatch = new CountDownLatch(1);
    private final ServiceConnection connection = new Connection();
    /** 对端退役即失效并解绑；unlink 由 deactivate 完成。 */
    private final IBinder.DeathRecipient peerDeath = this::deactivate;

    /** 登记包改动（组件/更新/卸载）即失效并解绑，既有证据随之作废。 */
    private final BroadcastReceiver packageWatch = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            deactivate();
        }
    };

    // ---- 以下状态全部由 stateLock 保护 ----
    private boolean active = true;
    private boolean bound;
    private IBinder binder;
    private IOpenCodeOfflineSession session;
    /** store 模式：root 控制 Binder 句柄；与子会话同时发布、同时失效。 */
    private IOpenCodeStoreControl control;
    /** store 模式：子会话原始 Binder，用于解除其独立死亡通知。 */
    private IBinder sessionBinder;
    /** connect 总截止（store 握手同受其约束）；仅绑定建立期内有效。 */
    private long connectDeadlineNanos;
    /** store 握手失败码：绑定等待被唤醒后优先上抛，避免误报 UNAVAILABLE。 */
    private IOException handshakeFailure;
    /** 每连接唯一的独占在途事务（CallTask 或 StoreTask）；占用期间新调用立即 BUSY。 */
    private Object inFlight;
    private StoreTask verification;

    private OpenCodeBinderClient(Context appContext, String packageName, ComponentName component,
            boolean storeMode) {
        this.appContext = appContext;
        this.packageName = packageName;
        this.component = component;
        this.storeMode = storeMode;
    }

    /**
     * 按受信安装登记连接目标服务；期望值仅向系统 PackageManager 求证，绝不采信
     * 服务端回显。阻塞、耗时，禁止主线程调用。
     *
     * @param timeoutMillis 连接总截止（0 < t <= 15000）：覆盖 SHA 取得跨度与绑定
     *                      等待两个阶段，二者各自受其约束
     * @throws IOException 消息为 OPENCODE_IPC_* 稳定错误码
     */
    public static OpenCodeBinderClient connect(Context context, String packageName, String serviceClass,
            String signerSha256, String runtimeFilename, String runtimeArtifactSha256, int timeoutMillis)
            throws IOException {
        return connectShared(context, packageName, serviceClass, signerSha256, runtimeFilename,
                runtimeArtifactSha256, timeoutMillis, false);
    }

    /**
     * 按同一登记核验流程建立 store 控制路线：显式 action 为
     * {@link #ACTION_BIND_STORE_V1}，组件与前后安装快照、原生库摘要核验与
     * {@link #connect} 完全一致。取回 root Binder 后在有界传输线程上于同一总
     * 截止内核验完整描述符并 openSession 取子会话 Binder；root 与子都必须是
     * 远端 Binder，各自独立登记死亡通知。新路线任一步失败即整路失败，绝不
     * 降级旧 action。阻塞、耗时，禁止主线程调用。
     *
     * @param timeoutMillis 连接总截止（0 < t <= 15000）：覆盖 SHA 取得跨度、绑定
     *                      等待与 store 握手各阶段
     * @throws IOException 消息为 OPENCODE_IPC_* 稳定错误码
     */
    public static OpenCodeBinderClient connectStore(Context context, String packageName, String serviceClass,
            String signerSha256, String runtimeFilename, String runtimeArtifactSha256, int timeoutMillis)
            throws IOException {
        return connectShared(context, packageName, serviceClass, signerSha256, runtimeFilename,
                runtimeArtifactSha256, timeoutMillis, true);
    }

    /** connect/connectStore 共用入口：校验、登记核验与绑定完全一致，仅 action 与后续握手不同。 */
    private static OpenCodeBinderClient connectShared(Context context, String packageName, String serviceClass,
            String signerSha256, String runtimeFilename, String runtimeArtifactSha256, int timeoutMillis,
            boolean storeMode)
            throws IOException {
        rejectUiThread();
        // 总截止自入口起算；后续 SHA 哈希与绑定等待分别核对剩余时间。
        long deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(timeoutMillis);
        if (context == null) throw invalidRequest();
        String pkg = validatePackageName(packageName);
        String service = validateServiceClass(serviceClass);
        String signer = validateSha256(signerSha256);
        String soName = validateSoFilename(runtimeFilename);
        String artifact = validateSha256(runtimeArtifactSha256);
        if (timeoutMillis <= 0 || timeoutMillis > MAX_CALL_TIMEOUT_MILLIS) throw invalidRequest();
        // 28 以下没有可核的当前证书证据（GET_SIGNATURES 链、回显值都不算证明）。
        if (Build.VERSION.SDK_INT < 28) throw new IOException(ERR_UNAVAILABLE);

        Context app = context.getApplicationContext() != null
                ? context.getApplicationContext() : context;
        InstallSnapshot expected = verifyRegistration(app, pkg, service, signer, soName, artifact, deadline);

        OpenCodeBinderClient client = new OpenCodeBinderClient(app, pkg, new ComponentName(pkg, service),
                storeMode);
        try {
            client.bind(deadline, expected);
        } catch (IOException e) {
            client.close();
            throw e;
        } catch (RuntimeException e) {
            client.close();
            throw new IOException(ERR_UNAVAILABLE, e);
        }
        return client;
    }

    /** 当前连接是否有效（active、已接受绑定、对端存活）；只读本地状态，不发事务。 */
    public boolean isCurrent() {
        synchronized (stateLock) {
            return active && binder != null && binder.isBinderAlive() && session != null
                    && (!storeMode || (control != null && sessionBinder != null
                    && sessionBinder.isBinderAlive()));
        }
    }

    /**
     * 发起一次在途事务并等待整体截止时间内的回执；截止自入口起算。事务发往
     * 子会话 Binder（会话模式为服务 Binder 本身，store 模式为 openSession 返回
     * 的会话）。阻塞，禁止主线程调用。
     *
     * @param request 严格报文字节（非空且 <= 32 KiB）；入队前克隆，调用方此后
     *                修改原数组不影响本次事务
     * @param timeoutMillis 握手/健康 (0, 2000]，其余 (0, 15000]
     * @return envelope 原样字节；readSession 另带原样 FD（由调用方关闭）
     * @throws IOException 消息为 OPENCODE_IPC_*；失效后须由上层显式重连
     */
    public OpenCodeReadReply call(int method, byte[] request, int timeoutMillis) throws IOException {
        rejectUiThread();
        long deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(timeoutMillis);
        CallTask task;
        synchronized (stateLock) {
            if (!active || session == null) throw new IOException(ERR_UNAVAILABLE);
            validateCall(method, request, timeoutMillis);
            if (inFlight != null || verification != null) throw new IOException(ERR_BUSY);
            // 克隆调用方可变数组；worker 只读副本，杜绝发送期间被篡改。
            task = new CallTask(method, request.clone(), deadline);
            inFlight = task;
            try {
                TRANSPORT.execute(() -> runTask(task));
            } catch (RejectedExecutionException e) {
                inFlight = null;
                // 进程级线程上界已满：立即失败，不排队制造积压。
                throw new IOException(ERR_BUSY, e);
            }
        }
        try {
            long remaining = deadline - System.nanoTime();
            if (remaining <= 0 || !task.done.await(remaining, TimeUnit.NANOSECONDS)) {
                discard(task);
                throw new IOException(ERR_TIMEOUT);
            }
            synchronized (stateLock) {
                if (deadline - System.nanoTime() <= 0) {
                    discardLocked(task);
                    throw new IOException(ERR_TIMEOUT);
                }
                if (!active || binder == null || !binder.isBinderAlive() || task.abandoned) {
                    discardLocked(task);
                    throw new IOException(ERR_UNAVAILABLE);
                }
                inFlight = null;
                if (task.failure != null) throw task.failure;
                OpenCodeReadReply reply = task.reply;
                task.reply = null; // 仅此处把 FD 所有权交给调用方。
                if (reply == null) throw new IOException(ERR_UNAVAILABLE);
                return reply;
            }
        } catch (InterruptedException e) {
            discard(task);
            Thread.currentThread().interrupt();
            throw new IOException(ERR_UNAVAILABLE);
        }
    }

    // ------------------------------------------------------------ store 控制路线

    /**
     * store attach 事务：走 root 控制 Binder，子会话句柄与回调对象原样转接远端，
     * 本端不实现也不解析回调内容。有界传输线程执行，等待回执期间不持任何锁，
     * 远端 confirm 反调不会死锁。阻塞，禁止主线程调用。
     *
     * @param request 包络字节（非空且 <= 32 KiB）；入队前克隆，调用方此后修改
     *                原数组不影响本次事务
     * @param callback 图像存储回调；仅原样转接给远端 attach
     * @param timeoutMillis (0, 2000]
     * @return envelope 原样字节（非空且 <= 32 KiB）
     * @throws IOException 消息为 OPENCODE_IPC_*；失效后须由上层显式重连
     */
    public byte[] attach(byte[] request, IOpenCodeImageStore callback, int timeoutMillis)
            throws IOException {
        if (callback == null) throw invalidRequest();
        return submitStore(request, timeoutMillis, MAX_SHORT_TIMEOUT_MILLIS,
                StoreOp.ATTACH, callback, null);
    }

    public byte[] prepareStore(byte[] request, int timeoutMillis) throws IOException {
        return submitStore(request, timeoutMillis, MAX_CALL_TIMEOUT_MILLIS,
                StoreOp.PREPARE, null, null);
    }

    /** 宿主已经撤销本地授权后尽力通知对端。关闭和解绑不等待对端成功。 */
    public byte[] detach(byte[] request, int timeoutMillis) throws IOException {
        return submitStore(request, timeoutMillis, MAX_SHORT_TIMEOUT_MILLIS,
                StoreOp.DETACH, null, null);
    }

    /** 上层提供本次映像的只读管道；客户端仅管理跨 Binder 传输所用副本。 */
    public byte[] verifyImage(byte[] request, ParcelFileDescriptor image, int timeoutMillis)
            throws IOException {
        if (image == null) throw invalidRequest();
        return submitStore(request, timeoutMillis, MAX_CALL_TIMEOUT_MILLIS,
                StoreOp.VERIFY, null, image);
    }

    /**
     * store 事务公共入口：校验包络与期限后占用普通会话的独占在途槽，交有界
     * 传输线程执行并等待整体截止内的回执；全程不持锁等待远端。
     */
    private byte[] submitStore(byte[] request, int timeoutMillis, int maxTimeoutMillis,
            StoreOp op, IOpenCodeImageStore callback, ParcelFileDescriptor image) throws IOException {
        rejectUiThread();
        if (timeoutMillis <= 0 || timeoutMillis > maxTimeoutMillis) throw invalidRequest();
        if (request == null || request.length == 0 || request.length > MAX_ENVELOPE_BYTES) {
            throw invalidRequest();
        }
        long deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(timeoutMillis);
        StoreTask task;
        synchronized (stateLock) {
            if (!active || control == null || session == null) throw new IOException(ERR_UNAVAILABLE);
            boolean verify = op == StoreOp.VERIFY;
            if (verify) {
                if (verification != null) throw new IOException(ERR_BUSY);
                long outerDeadline;
                if (inFlight instanceof StoreTask outer && outer.op == StoreOp.PREPARE
                        && !outer.finished && !outer.abandoned) {
                    outerDeadline = outer.deadline;
                } else if (inFlight instanceof CallTask outer
                        && outer.method == METHOD_CREATE_SESSION && !outer.finished && !outer.abandoned) {
                    outerDeadline = outer.deadline;
                } else {
                    throw invalidRequest();
                }
                if (outerDeadline - deadline < 0) deadline = outerDeadline;
                if (deadline - System.nanoTime() <= 0) throw new IOException(ERR_TIMEOUT);
            } else if (inFlight != null || verification != null) {
                throw new IOException(ERR_BUSY);
            }
            // 克隆调用方可变数组；worker 只读副本，杜绝发送期间被篡改。
            byte[] envelope = request.clone();
            ParcelFileDescriptor sendImage = null;
            if (verify) {
                try {
                    sendImage = image.dup();
                } catch (IOException e) {
                    throw new IOException(ERR_UNAVAILABLE, e);
                }
            }
            task = new StoreTask(op, envelope, callback, sendImage, deadline);
            if (verify) verification = task;
            else inFlight = task;
            try {
                (verify ? VERIFICATION : TRANSPORT).execute(() -> runStoreTask(task));
            } catch (RejectedExecutionException e) {
                clearStoreSlotLocked(task);
                closeImage(sendImage);
                // 进程级线程上界已满：立即失败，不排队制造积压。
                throw new IOException(ERR_BUSY, e);
            }
        }
        try {
            long remaining = deadline - System.nanoTime();
            if (remaining <= 0 || !task.done.await(remaining, TimeUnit.NANOSECONDS)) {
                discardStore(task);
                throw new IOException(ERR_TIMEOUT);
            }
            synchronized (stateLock) {
                if (deadline - System.nanoTime() <= 0) {
                    discardStoreLocked(task);
                    throw new IOException(ERR_TIMEOUT);
                }
                if (!active || task.abandoned) {
                    discardStoreLocked(task);
                    throw new IOException(ERR_UNAVAILABLE);
                }
                clearStoreSlotLocked(task);
                if (task.failure != null) throw task.failure;
                byte[] reply = task.reply;
                if (reply == null) throw new IOException(ERR_UNAVAILABLE);
                return reply;
            }
        } catch (InterruptedException e) {
            discardStore(task);
            Thread.currentThread().interrupt();
            throw new IOException(ERR_UNAVAILABLE);
        }
    }

    /** 幂等关闭：解绑、解除 root/子死亡通知、注销接收器并弃置在途事务的 FD。 */
    @Override
    public void close() {
        deactivate();
    }

    // ------------------------------------------------------------ 生命周期

    /** 显式 ComponentName 绑定；总截止约束绑定等待，成功后复核安装快照。 */
    private void bind(long deadline, InstallSnapshot expected) throws IOException {
        try {
            // 先登记包变动监听，再绑定：连接窗口内发生变动同样失效。
            appContext.registerReceiver(packageWatch, packageWatchFilter());
        } catch (RuntimeException e) {
            throw new IOException(ERR_UNAVAILABLE, e);
        }

        Intent intent = new Intent();
        // 只认显式 ComponentName，绝不做隐式 action 解析；store 路线用正式显式
        // action，任一步失败即整路失败，绝不回退旧 session action。
        intent.setComponent(component);
        intent.setAction(storeMode ? ACTION_BIND_STORE_V1 : IOpenCodeOfflineSession.class.getName());

        boolean enqueued;
        synchronized (stateLock) {
            if (!active) throw new IOException(ERR_UNAVAILABLE);
            // store 握手与绑定共用同一连接总截止。
            connectDeadlineNanos = deadline;
            try {
                // SecurityException 亦属运行时异常，统一按绑定被拒处理。
                enqueued = appContext.bindService(intent, connection, Context.BIND_AUTO_CREATE);
            } catch (RuntimeException e) {
                throw new IOException(ERR_UNAVAILABLE, e);
            }
            bound = enqueued;
        }
        if (!enqueued) throw new IOException(ERR_UNAVAILABLE);

        boolean success = false;
        try {
            while (true) {
                long remaining = deadline - System.nanoTime();
                if (remaining <= 0) throw new IOException(ERR_TIMEOUT);
                // deactivate 会倒计数唤醒本等待；唤醒后锁内复查连接状态。
                if (connectLatch.await(remaining, TimeUnit.NANOSECONDS)) {
                    synchronized (stateLock) {
                        // store 握手失败以稳定码优先上抛；否则按失效处理。
                        if (handshakeFailure != null) throw handshakeFailure;
                        if (active && session != null) break;
                        throw new IOException(ERR_UNAVAILABLE);
                    }
                }
            }
            // 绑定后复核安装快照：uid、证书、lastUpdateTime、安装路径、isolated。
            if (!snapshot(appContext, packageName, component.getClassName()).matches(expected)) {
                throw new IOException(ERR_IDENTITY_MISMATCH);
            }
            if (deadline - System.nanoTime() <= 0) throw new IOException(ERR_TIMEOUT);
            if (!isCurrent()) throw new IOException(ERR_UNAVAILABLE);
            success = true;
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            throw new IOException(ERR_UNAVAILABLE);
        } finally {
            if (!success) deactivate();
        }
    }

    private final class Connection implements ServiceConnection {
        @Override
        public void onServiceConnected(ComponentName name, IBinder service) {
            long handshakeDeadline;
            synchronized (stateLock) {
                if (!active) return;
                // 接受前精确核对回调组件；不匹配即失效。
                if (!component.equals(name)) {
                    deactivate();
                    return;
                }
                // 空 Binder 或本地 Binder 都不能作为隔离进程目标的证明。
                if (binder != null || service == null || service instanceof Binder
                        || service.queryLocalInterface(storeMode
                                ? STORE_ROOT_DESCRIPTOR : IOpenCodeOfflineSession.Stub.DESCRIPTOR) != null) {
                    deactivate();
                    return;
                }
                if (!storeMode) {
                    try {
                        service.linkToDeath(peerDeath, 0);
                    } catch (RemoteException e) {
                        deactivate();
                        return;
                    }
                    binder = service;
                    session = IOpenCodeOfflineSession.Stub.asInterface(service);
                    connectLatch.countDown();
                    return;
                }
                // store 模式：完整描述符核验与 openSession 都是远端调用，交有界
                // 传输线程在同一连接总截止内完成，绝不占用主线程或持有 stateLock。
                handshakeDeadline = connectDeadlineNanos;
            }
            try {
                TRANSPORT.execute(() -> runStoreHandshake(service, handshakeDeadline));
            } catch (RejectedExecutionException e) {
                deactivate();
            }
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            // 宿主进程死亡：失效并解绑；由上层显式重连，不自动恢复。
            deactivate();
        }

        @Override
        public void onBindingDied(ComponentName name) {
            deactivate();
        }

        @Override
        public void onNullBinding(ComponentName name) {
            deactivate();
        }
    }

    /** 失效并解绑（幂等）。弃置在途事务：已放入未取走的 FD 一律关闭。 */
    private void deactivate() {
        synchronized (stateLock) {
            if (!active) return;
            active = false;
            session = null;
            control = null;
            if (binder != null) {
                try {
                    binder.unlinkToDeath(peerDeath, 0);
                } catch (NoSuchElementException ignored) {
                    // 死亡通知已触发或尚未链接，忽略。
                }
                binder = null;
            }
            // 子会话 Binder 的独立死亡通知一并解除。
            if (sessionBinder != null) {
                try {
                    sessionBinder.unlinkToDeath(peerDeath, 0);
                } catch (NoSuchElementException ignored) {
                    // 死亡通知已触发或尚未链接，忽略。
                }
                sessionBinder = null;
            }
            if (bound) {
                bound = false;
                try {
                    appContext.unbindService(connection);
                } catch (RuntimeException e) {
                    Log.w(LOG_TAG, "operation=unbind-failed type=" + e.getClass().getSimpleName());
                }
            }
            // 幂等注销；未注册成功时抛 IAE，忽略即可。
            try {
                appContext.unregisterReceiver(packageWatch);
            } catch (IllegalArgumentException alreadyGone) {
                // 接收器未注册或已注销，忽略。
            }
            if (inFlight instanceof StoreTask) {
                discardStoreLocked((StoreTask) inFlight);
            } else if (inFlight instanceof CallTask) {
                discardLocked((CallTask) inFlight);
            }
            if (verification != null) discardStoreLocked(verification);
            inFlight = null;
            connectLatch.countDown();
        }
    }

    /**
     * 有界传输线程执行：逐一核验 root/子完整描述符并 openSession；root 与子都
     * 必须是远端 Binder，各自独立登记死亡通知。任何一步失败或迟到即整路失败，
     * 结果绝不在失效后发布。
     */
    private void runStoreHandshake(IBinder root, long deadline) {
        IOException failure = null;
        IBinder subBinder = null;
        IOpenCodeStoreControl storeControl = null;
        IOpenCodeOfflineSession subSession = null;
        boolean rootLinked = false;
        boolean subLinked = false;
        try {
            if (deadline - System.nanoTime() <= 0) throw new IOException(ERR_TIMEOUT);
            String descriptor = root.getInterfaceDescriptor();
            if (!STORE_ROOT_DESCRIPTOR.equals(descriptor)) {
                throw new IOException(ERR_IDENTITY_MISMATCH);
            }
            root.linkToDeath(peerDeath, 0);
            rootLinked = true;
            storeControl = IOpenCodeStoreControl.Stub.asInterface(root);
            if (deadline - System.nanoTime() <= 0) throw new IOException(ERR_TIMEOUT);
            // lifetime Binder 由本 client 持有直至 close；远端借它监视本端存活。
            subSession = storeControl.openSession(lifetime);
            subBinder = subSession == null ? null : subSession.asBinder();
            if (subBinder == null || subBinder instanceof Binder
                    || subBinder.queryLocalInterface(SESSION_SUB_DESCRIPTOR) != null) {
                throw new IOException(ERR_IDENTITY_MISMATCH);
            }
            if (deadline - System.nanoTime() <= 0) throw new IOException(ERR_TIMEOUT);
            if (!SESSION_SUB_DESCRIPTOR.equals(subBinder.getInterfaceDescriptor())) {
                throw new IOException(ERR_IDENTITY_MISMATCH);
            }
            subBinder.linkToDeath(peerDeath, 0);
            subLinked = true;
            if (deadline - System.nanoTime() <= 0) throw new IOException(ERR_TIMEOUT);
        } catch (IOException e) {
            failure = e;
        } catch (RemoteException e) {
            failure = new IOException(ERR_UNAVAILABLE, e);
        } catch (RuntimeException e) {
            failure = new IOException(ERR_UNAVAILABLE, e);
        }
        synchronized (stateLock) {
            if (!active) {
                // 连接已失效：deactivate 时两者尚未发布，自行补 unlink，结果作废。
                unlinkDeathQuietly(rootLinked, root);
                unlinkDeathQuietly(subLinked, subBinder);
                return;
            }
            if (failure != null) {
                unlinkDeathQuietly(rootLinked, root);
                unlinkDeathQuietly(subLinked, subBinder);
                // 日志只含稳定码，不记录远端细节。
                Log.w(LOG_TAG, "operation=store-handshake-failed code=" + failure.getMessage());
                handshakeFailure = failure;
                deactivate();
                return;
            }
            binder = root;
            control = storeControl;
            session = subSession;
            sessionBinder = subBinder;
            connectLatch.countDown();
        }
    }

    /** 解除死亡通知；未链接或已触发时静默忽略。 */
    private void unlinkDeathQuietly(boolean linked, IBinder target) {
        if (!linked || target == null) return;
        try {
            target.unlinkToDeath(peerDeath, 0);
        } catch (NoSuchElementException ignored) {
            // 死亡通知已触发或尚未链接，忽略。
        }
    }

    // ------------------------------------------------------------ 传输线程

    /** 池线程执行体：锁内取上下文 → 锁外事务 → 锁内转移或弃置回执。 */
    private void runTask(CallTask task) {
        IOpenCodeOfflineSession remote;
        boolean live;
        synchronized (stateLock) {
            if (task.abandoned || task.deadline - System.nanoTime() <= 0) {
                discardLocked(task);
                finishLocked(task);
                return;
            }
            remote = session;
            live = active && remote != null && binder != null && binder.isBinderAlive();
        }
        OpenCodeReadReply reply = null;
        IOException failure;
        if (live) {
            failure = null;
            try {
                reply = transact(remote, task.method, task.request);
            } catch (IOException e) {
                failure = e;
            } catch (RuntimeException e) {
                failure = new IOException(ERR_UNAVAILABLE, e);
            }
        } else {
            failure = new IOException(ERR_UNAVAILABLE);
        }
        synchronized (stateLock) {
            if (task.abandoned || !active || task.deadline - System.nanoTime() <= 0) {
                // 弃置/迟到回执：绝不转移，FD 就地关闭。
                closeReply(reply);
                discardLocked(task);
            } else if (failure != null) {
                task.failure = failure;
            } else {
                task.reply = reply;
            }
            finishLocked(task);
        }
    }

    /** 仍待接收的回执留在槽内，保证连接退役时能关闭未转移的 FD。 */
    private void finishLocked(CallTask task) {
        task.finished = true;
        if (task.abandoned && inFlight == task) inFlight = null;
        task.done.countDown();
    }

    /**
     * 超时/中断/失效路径：放弃任务；已放入但未取走的回执（含 FD）绝不
     * 交付调用方，一律关闭。迟到的回执由 runTask 按 abandoned 弃置。
     */
    private void discard(CallTask task) {
        synchronized (stateLock) {
            discardLocked(task);
        }
    }

    private void discardLocked(CallTask task) {
        task.abandoned = true;
        closeReply(task.reply);
        task.reply = null;
        if (task.finished && inFlight == task) inFlight = null;
        task.done.countDown();
    }

    private void discardStore(StoreTask task) {
        synchronized (stateLock) {
            discardStoreLocked(task);
        }
    }

    private void discardStoreLocked(StoreTask task) {
        task.abandoned = true;
        if (task.finished) clearStoreSlotLocked(task);
        task.done.countDown();
    }

    private void finishStoreLocked(StoreTask task) {
        task.finished = true;
        if (task.abandoned) clearStoreSlotLocked(task);
        task.done.countDown();
    }

    /** 仅清理仍归属本任务的独占槽位；store 回执无 FD，无需弃置。 */
    private void clearStoreSlotLocked(StoreTask task) {
        if (inFlight == task) inFlight = null;
        if (verification == task) verification = null;
    }

    private static void closeImage(ParcelFileDescriptor image) {
        if (image == null) return;
        try {
            image.close();
        } catch (IOException ignored) {
            // 只回收传输副本，调用者仍负责原管道。
        }
    }

    /** 按方法号分派；只传字节与 FD，不读内容。 */
    private static OpenCodeReadReply transact(IOpenCodeOfflineSession remote, int method, byte[] request)
            throws IOException {
        try {
            switch (method) {
                case METHOD_HANDSHAKE:
                    return envelopeOnly(remote.handshake(request));
                case METHOD_HEALTH:
                    return envelopeOnly(remote.health(request));
                case METHOD_CREATE_SESSION:
                    return envelopeOnly(remote.createSession(request));
                case METHOD_READ_SESSION: {
                    OpenCodeReadReply reply = remote.readSession(request);
                    if (reply == null) throw new IOException(ERR_UNAVAILABLE);
                    return reply;
                }
                case METHOD_GET_CREATE_STATUS:
                    return envelopeOnly(remote.getCreateStatus(request));
                default:
                    throw invalidRequest();
            }
        } catch (DeadObjectException e) {
            throw new IOException(ERR_UNAVAILABLE, e);
        } catch (RemoteException e) {
            throw new IOException(ERR_UNAVAILABLE, e);
        }
    }

    /** 非 read 回 RPC：byte[] 原样装 envelope，FD 恒为 null。 */
    private static OpenCodeReadReply envelopeOnly(byte[] bytes) {
        OpenCodeReadReply reply = new OpenCodeReadReply();
        reply.envelope = bytes == null ? new byte[0] : bytes;
        reply.messagePage = null;
        return reply;
    }

    /** 迟到、弃置或已失效回执中的 FD 必须就地关闭，不得外漏。 */
    private static void closeReply(OpenCodeReadReply reply) {
        if (reply != null && reply.messagePage != null) {
            try {
                reply.messagePage.close();
            } catch (IOException ignored) {
                // 关闭失败无补救；FD 由内核最终回收。
            }
        }
    }

    /** 池线程执行体：store 事务锁外执行；迟到/弃置/失效回执一律不发布。 */
    private void runStoreTask(StoreTask task) {
        byte[] reply = null;
        IOException failure;
        IOpenCodeStoreControl root;
        IOpenCodeOfflineSession sub;
        IOpenCodeImageStore callback;
        boolean live;
        synchronized (stateLock) {
            if (task.abandoned || task.deadline - System.nanoTime() <= 0) {
                closeImage(task.image);
                discardStoreLocked(task);
                finishStoreLocked(task);
                return;
            }
            root = control;
            sub = session;
            callback = task.callback;
            live = active && root != null && sub != null
                    && binder != null && binder.isBinderAlive()
                    && sessionBinder != null && sessionBinder.isBinderAlive();
        }
        if (live) {
            failure = null;
            try {
                reply = transactStore(root, task, sub, callback);
            } catch (IOException e) {
                failure = e;
            } catch (RuntimeException e) {
                failure = new IOException(ERR_UNAVAILABLE, e);
            }
        } else {
            failure = new IOException(ERR_UNAVAILABLE);
        }
        closeImage(task.image);
        synchronized (stateLock) {
            if (task.abandoned || !active || task.deadline - System.nanoTime() <= 0) {
                // 迟到回执一律不发布结果。
                discardStoreLocked(task);
                finishStoreLocked(task);
            } else {
                task.failure = failure;
                task.reply = reply;
                finishStoreLocked(task);
            }
        }
    }

    /** store 事务分派：只传字节、子会话句柄与回调，不读内容；回执包络非空且受上限约束。 */
    private static byte[] transactStore(IOpenCodeStoreControl root, StoreTask task,
            IOpenCodeOfflineSession session, IOpenCodeImageStore callback) throws IOException {
        try {
            byte[] reply = switch (task.op) {
                case ATTACH -> root.attach(session, task.request, callback);
                case PREPARE -> root.prepareStore(task.request);
                case VERIFY -> root.verifyImage(task.request, task.image);
                case DETACH -> root.detach(task.request);
            };
            if (reply == null || reply.length == 0 || reply.length > MAX_ENVELOPE_BYTES) {
                throw new IOException(ERR_UNAVAILABLE);
            }
            return reply;
        } catch (DeadObjectException e) {
            throw new IOException(ERR_UNAVAILABLE, e);
        } catch (RemoteException e) {
            throw new IOException(ERR_UNAVAILABLE, e);
        }
    }

    // ------------------------------------------------------------ 登记核验

    /** 只监听目标登记包的组件变更、更新与卸载广播（受保护系统广播）。 */
    private IntentFilter packageWatchFilter() {
        IntentFilter filter = new IntentFilter();
        filter.addAction(Intent.ACTION_PACKAGE_CHANGED);
        filter.addAction(Intent.ACTION_PACKAGE_REPLACED);
        filter.addAction(Intent.ACTION_PACKAGE_REMOVED);
        filter.addDataScheme("package");
        filter.addDataSchemeSpecificPart(packageName, PatternMatcher.PATTERN_LITERAL);
        return filter;
    }

    /** 系统 PackageManager 求证并返回快照；原生库摘要核验受总截止约束。 */
    private static InstallSnapshot verifyRegistration(Context app, String pkg, String serviceClass,
            String signer, String soName, String artifact, long deadline) throws IOException {
        InstallSnapshot expected = snapshot(app, pkg, serviceClass);
        // 登记端要求隔离进程运行；非 isolated 的同名服务一律拒绝。
        if (!expected.isolated || !expected.signer.equals(signer)) {
            throw new IOException(ERR_IDENTITY_MISMATCH);
        }
        verifyRuntimeArtifact(expected.nativeLibraryDir, soName, artifact, deadline);
        return expected;
    }

    /** 当前安装快照：uid、当前签名证书、lastUpdateTime、路径、组件与 isolated。 */
    private static InstallSnapshot snapshot(Context app, String pkg, String serviceClass)
            throws IOException {
        PackageManager pm = app.getPackageManager();
        PackageInfo info;
        try {
            info = pm.getPackageInfo(pkg,
                    PackageManager.GET_SERVICES | PackageManager.GET_SIGNING_CERTIFICATES);
        } catch (PackageManager.NameNotFoundException e) {
            throw new IOException(ERR_NOT_FOUND);
        } catch (RuntimeException e) {
            throw new IOException(ERR_UNAVAILABLE, e);
        }
        if (Build.VERSION.SDK_INT < 28) throw new IOException(ERR_UNAVAILABLE);
        SigningInfo signing = info.signingInfo;
        Signature[] signers = signing == null ? null : signing.getApkContentsSigners();
        // 当前签名证书必须唯一；多签名者无法由单证书证明。
        if (signers == null || signers.length != 1) throw new IOException(ERR_IDENTITY_MISMATCH);
        String signer = sha256Hex(signers[0].toByteArray());
        ServiceInfo target = findService(info, pkg, serviceClass);
        ApplicationInfo application = info.applicationInfo;
        if (application == null) throw new IOException(ERR_UNAVAILABLE);
        return new InstallSnapshot(application.uid, signer, info.lastUpdateTime, application.sourceDir,
                application.nativeLibraryDir, target.enabled,
                (target.flags & ServiceInfo.FLAG_ISOLATED_PROCESS) != 0);
    }

    /** 精确全类名匹配；组件被禁用视同无登记。 */
    private static ServiceInfo findService(PackageInfo info, String pkg, String serviceClass)
            throws IOException {
        ServiceInfo[] services = info.services;
        if (services != null) {
            for (ServiceInfo service : services) {
                if (serviceClass.equals(service.name) && pkg.equals(service.packageName)) {
                    if (!service.enabled) throw new IOException(ERR_NOT_FOUND);
                    return service;
                }
            }
        }
        throw new IOException(ERR_NOT_FOUND);
    }

    /**
     * 核原生库摘要：仅接受当前受控、已解包（extractNativeLibs=true）的
     * arm64 原生库——用实际 nativeLibraryDir 下的固定文件名读取真实字节；
     * 拒绝缺失、符号链接、非普通文件与 ".."，不在 APK/split 成员中猜 ABI
     * 回退。哈希全程受总截止约束，超时即 TIMEOUT。
     */
    private static void verifyRuntimeArtifact(String nativeLibraryDir, String soName,
            String expectedDigest, long deadline) throws IOException {
        if (nativeLibraryDir == null) throw new IOException(ERR_IDENTITY_MISMATCH);
        Path candidate = Paths.get(nativeLibraryDir, soName);
        if (!Files.exists(candidate, LinkOption.NOFOLLOW_LINKS)
                || Files.isSymbolicLink(candidate)
                || !Files.isRegularFile(candidate, LinkOption.NOFOLLOW_LINKS)) {
            throw new IOException(ERR_IDENTITY_MISMATCH);
        }
        if (!sha256Hex(candidate, deadline).equals(expectedDigest)) {
            throw new IOException(ERR_IDENTITY_MISMATCH);
        }
    }

    // ------------------------------------------------------------ 校验工具

    private static void validateCall(int method, byte[] request, int timeoutMillis) throws IOException {
        if (method < METHOD_HANDSHAKE || method > METHOD_GET_CREATE_STATUS) throw invalidRequest();
        int limit = method == METHOD_HANDSHAKE || method == METHOD_HEALTH
                ? MAX_SHORT_TIMEOUT_MILLIS : MAX_CALL_TIMEOUT_MILLIS;
        if (timeoutMillis <= 0 || timeoutMillis > limit) throw invalidRequest();
        if (request == null || request.length == 0 || request.length > MAX_ENVELOPE_BYTES) {
            throw invalidRequest();
        }
    }

    /** 拒绝 UI 线程：connect/connectStore/call/attach 均阻塞等待，只允许后台工作线程调用。 */
    private static void rejectUiThread() throws IOException {
        if (Looper.myLooper() == Looper.getMainLooper()) throw invalidRequest();
    }

    private static String validatePackageName(String value) throws IOException {
        if (value == null || !PACKAGE_NAME_PATTERN.matcher(value).matches()) throw invalidRequest();
        return value;
    }

    private static String validateServiceClass(String value) throws IOException {
        // 必须是完整类名（含 '.'），禁止相对名与路径分隔符。
        if (value == null || !value.contains(".") || value.startsWith(".")
                || !SERVICE_CLASS_PATTERN.matcher(value).matches()) {
            throw invalidRequest();
        }
        return value;
    }

    private static String validateSoFilename(String value) throws IOException {
        if (value == null || value.contains("..") || !SO_FILENAME_PATTERN.matcher(value).matches()) {
            throw invalidRequest();
        }
        return value;
    }

    /** 仅接受确切的 "sha256:" + 64 位小写十六进制，不做大小写归一。 */
    private static String validateSha256(String value) throws IOException {
        final String prefix = "sha256:";
        if (value == null || !value.startsWith(prefix)
                || !HEX64_PATTERN.matcher(value.substring(prefix.length())).matches()) {
            throw invalidRequest();
        }
        return value.substring(prefix.length());
    }

    private static IOException invalidRequest() {
        return new IOException(ERR_INVALID_REQUEST);
    }

    /** 流式哈希文件字节；每个缓冲检查总截止，超时即 TIMEOUT。 */
    private static String sha256Hex(Path file, long deadline) throws IOException {
        MessageDigest digest = newDigest();
        try (InputStream in = Files.newInputStream(file, LinkOption.NOFOLLOW_LINKS)) {
            byte[] buffer = new byte[64 * 1024];
            int read;
            while ((read = in.read(buffer)) > 0) {
                if (deadline - System.nanoTime() <= 0) throw new IOException(ERR_TIMEOUT);
                digest.update(buffer, 0, read);
            }
        } catch (IOException e) {
            if (ERR_TIMEOUT.equals(e.getMessage())) throw e;
            throw new IOException(ERR_UNAVAILABLE, e);
        }
        if (deadline - System.nanoTime() <= 0) throw new IOException(ERR_TIMEOUT);
        return toHex(digest.digest());
    }

    private static String sha256Hex(byte[] data) throws IOException {
        return toHex(newDigest().digest(data));
    }

    private static MessageDigest newDigest() throws IOException {
        try {
            return MessageDigest.getInstance("SHA-256");
        } catch (NoSuchAlgorithmException e) {
            throw new IOException(ERR_UNAVAILABLE, e);
        }
    }

    private static String toHex(byte[] digest) {
        StringBuilder hex = new StringBuilder(digest.length * 2);
        for (byte b : digest) {
            hex.append(Character.forDigit((b >> 4) & 0xF, 16))
                    .append(Character.forDigit(b & 0xF, 16));
        }
        return hex.toString();
    }

    /** 安装快照：绑定成功后整体复核，任一字段漂移即身份失效。 */
    private static final class InstallSnapshot {
        final int uid;
        final String signer;
        final long lastUpdateTime;
        final String sourceDir;
        final String nativeLibraryDir;
        final boolean serviceEnabled;
        final boolean isolated;

        InstallSnapshot(int uid, String signer, long lastUpdateTime, String sourceDir,
                String nativeLibraryDir, boolean serviceEnabled, boolean isolated) {
            this.uid = uid;
            this.signer = signer;
            this.lastUpdateTime = lastUpdateTime;
            this.sourceDir = sourceDir;
            this.nativeLibraryDir = nativeLibraryDir;
            this.serviceEnabled = serviceEnabled;
            this.isolated = isolated;
        }

        boolean matches(InstallSnapshot other) {
            return other != null
                    && uid == other.uid
                    && signer.equals(other.signer)
                    && lastUpdateTime == other.lastUpdateTime
                    && safeEquals(sourceDir, other.sourceDir)
                    && safeEquals(nativeLibraryDir, other.nativeLibraryDir)
                    && serviceEnabled == other.serviceEnabled
                    && isolated == other.isolated;
        }

        private static boolean safeEquals(String a, String b) {
            return a == null ? b == null : a.equals(b);
        }
    }

    /** 单个在途事务；除 method/request 外的状态全部由 stateLock 保护。 */
    private static final class CallTask {
        final int method;
        final byte[] request;
        final CountDownLatch done = new CountDownLatch(1);
        final long deadline;
        boolean finished;
        boolean abandoned;
        IOException failure;
        OpenCodeReadReply reply;

        CallTask(int method, byte[] request, long deadline) {
            this.method = method;
            this.request = request;
            this.deadline = deadline;
        }
    }

    private enum StoreOp { ATTACH, PREPARE, VERIFY, DETACH }

    /** 单个 store 控制事务；与 CallTask 共用独占在途槽与线程池，回执只含 byte[]。 */
    private static final class StoreTask {
        final StoreOp op;
        final byte[] request;
        final IOpenCodeImageStore callback;
        final ParcelFileDescriptor image;
        final long deadline;
        final CountDownLatch done = new CountDownLatch(1);
        boolean finished;
        boolean abandoned;
        IOException failure;
        byte[] reply;

        StoreTask(StoreOp op, byte[] request, IOpenCodeImageStore callback,
                ParcelFileDescriptor image, long deadline) {
            this.op = op;
            this.request = request;
            this.callback = callback;
            this.image = image;
            this.deadline = deadline;
        }
    }
}
