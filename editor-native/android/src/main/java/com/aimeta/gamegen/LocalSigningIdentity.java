package com.aimeta.gamegen;

import android.content.Context;
import android.os.Looper;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.util.Log;

import com.aimeta.gamegen.signer.AndroidApkSigner;

import java.io.FileDescriptor;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.channels.FileLock;
import java.nio.charset.StandardCharsets;
import java.nio.file.FileAlreadyExistsException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.NoSuchFileException;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.nio.file.attribute.BasicFileAttributes;
import java.security.GeneralSecurityException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** 应用私有的一份 APK 开发签名身份。设备引用不会离开 Java 宿主。 */
public final class LocalSigningIdentity {
    private static final String LOG_TAG = "GameGenSigningStore";
    private static final String ABSENT = "{\"status\":\"absent\"}";
    private static final String PENDING = "{\"status\":\"pending\"}";
    private static final String REFERENCE = "gg-apk-dev-v1:[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-"
            + "[89ab][0-9a-f]{3}-[0-9a-f]{12}";
    private static final String SHA256 = "sha256:[0-9a-f]{64}";
    private static final String VERSION = "gg-device-apk-development-identity/1\n";
    private static final ExecutorService BACKGROUND = Executors.newSingleThreadExecutor();
    private static boolean statusQueued;
    private static boolean createQueued;
    private static String completedStatus;
    private static final Object PROCESS_LOCK = new Object();

    private LocalSigningIdentity() {}

    /** 由受信宿主调用。create 仅在界面明确确认之后分派给后台。 */
    public static synchronized String invoke(Context context, String operation) {
        if (!"create".equals(operation) && !"status".equals(operation)) return error("INVALID_OPERATION");
        boolean create = operation.equals("create");
        Context app = context.getApplicationContext();
        // Android 主线程和 egui 渲染线程都只排作业。status 轮询读取上次完成的状态。
        if (createQueued || (!create && statusQueued)) return PENDING;
        if (!create && completedStatus != null) {
            String result = completedStatus;
            completedStatus = null;
            return result;
        }
        completedStatus = null;
        if (create) createQueued = true;
        else statusQueued = true;
        BACKGROUND.execute(() -> {
            String observed = execute(app, create);
            synchronized (LocalSigningIdentity.class) {
                if (create) createQueued = false;
                else statusQueued = false;
                if (!createQueued) completedStatus = observed;
            }
        });
        return PENDING;
    }

    private static String execute(Context context, boolean create) {
        String status;
        try {
            AndroidApkSigner signer = inspect(context, create, true);
            status = signer == null ? ABSENT : ready(signer.describe().certificateSha256);
        } catch (Uncertain unknown) {
            status = error("SIGNING_IDENTITY_OUTCOME_UNKNOWN");
        } catch (InvalidRecord broken) {
            status = error("SIGNING_IDENTITY_INVALID_RECORD");
        } catch (IOException error) {
            status = error("SIGNING_IDENTITY_STORAGE_ERROR");
        } catch (GeneralSecurityException | RuntimeException error) {
            status = error("SIGNING_IDENTITY_UNAVAILABLE");
        }
        return status;
    }

    // 未来本机签名 worker 只取得非导出句柄。该入口既不生成密钥，也不泄露引用。
    static AndroidApkSigner openForSigning(Context context) throws IOException, GeneralSecurityException {
        if (Looper.myLooper() == Looper.getMainLooper()) throw new IOException("SIGNING_REQUIRES_WORKER");
        AndroidApkSigner signer = inspect(context.getApplicationContext(), false, false);
        if (signer == null) throw new GeneralSecurityException("SIGNING_IDENTITY_ABSENT");
        return signer;
    }

    private static AndroidApkSigner inspect(Context context, boolean create, boolean resumeConfirmed)
            throws IOException, GeneralSecurityException {
        // JVM 与文件锁分别保护相同进程和可能的另一宿主进程。
        synchronized (PROCESS_LOCK) {
            Path parent = context.getNoBackupFilesDir().toPath();
            Path root = parent.resolve("apk-development-signing-v1");
            ensureDirectory(root);
            syncDirectory(parent);
            try (FileChannel lock = FileChannel.open(root.resolve("identity.lock"), StandardOpenOption.CREATE,
                         StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS);
                 FileLock ignored = lock.lock()) {
                syncDirectory(root);
                return inspectLocked(root, create, resumeConfirmed);
            }
        }
    }

    private static AndroidApkSigner inspectLocked(Path root, boolean create, boolean resumeConfirmed)
            throws IOException, GeneralSecurityException {
        Path requestPath = root.resolve("request");
        Path submissionPath = root.resolve("submitted");
        Path receiptPath = root.resolve("ready");
        String request = read(requestPath);
        String submitted = read(submissionPath);
        String receipt = read(receiptPath);
        if (request == null) {
            if (submitted != null || receipt != null) throw new InvalidRecord();
            if (!create) return null;
            request = VERSION + AndroidApkSigner.newDevelopmentCredentialReference() + "\n";
            createDurable(root, requestPath, request);
        }
        if (!request.matches(VERSION + REFERENCE + "\n") || (submitted != null && !submitted.equals(request))
                || (receipt != null && (submitted == null || !receipt.matches(request + SHA256 + "\n")))) {
            throw new InvalidRecord();
        }
        String reference = request.substring(VERSION.length(), request.length() - 1);
        if (submitted == null) {
            if (!resumeConfirmed) throw new Uncertain();
            // 已持久化的 request 只可能来自用户确认。即使进程在提交前停止，
            // 下次读取也沿用它继续；提交后只允许按原标识追回已有密钥。
            // provider 只允许在提交标记持久化后调用一次。
            createDurable(root, submissionPath, request);
            try {
                AndroidApkSigner.provisionDevelopmentCredentialAfterConfirmation(reference);
            } catch (GeneralSecurityException unknown) {
                // 生成失败可能仍遗留有效条目；按原请求重查，避免改签或重复发起。
                if (AndroidApkSigner.findExisting(reference) == null) throw new Uncertain();
            }
        }
        AndroidApkSigner signer = AndroidApkSigner.findExisting(reference);
        if (signer == null) {
            if (receipt != null) throw new InvalidRecord();
            throw new Uncertain();
        }
        String observed = request + signer.describe().certificateSha256 + "\n";
        if (receipt == null) {
            createDurable(root, receiptPath, observed);
        } else if (!receipt.equals(observed)) {
            throw new InvalidRecord();
        }
        return signer;
    }

    private static void ensureDirectory(Path path) throws IOException {
        try {
            Files.createDirectory(path);
        } catch (FileAlreadyExistsException exists) {
            if (!Files.isDirectory(path, LinkOption.NOFOLLOW_LINKS)) throw new InvalidRecord();
        }
    }

    private static String read(Path path) throws IOException {
        try {
            BasicFileAttributes attributes = Files.readAttributes(path, BasicFileAttributes.class,
                    LinkOption.NOFOLLOW_LINKS);
            long size = attributes.size();
            if (!attributes.isRegularFile() || size < 1 || size > 256) throw new InvalidRecord();
            try (FileChannel input = FileChannel.open(path, StandardOpenOption.READ, LinkOption.NOFOLLOW_LINKS)) {
                if (input.size() != size) throw new InvalidRecord();
                ByteBuffer bytes = ByteBuffer.allocate((int) size);
                while (bytes.hasRemaining()) {
                    if (input.read(bytes) <= 0) throw new InvalidRecord();
                }
                return new String(bytes.array(), StandardCharsets.US_ASCII);
            }
        } catch (NoSuchFileException absent) {
            return null;
        }
    }

    private static void createDurable(Path directory, Path name, String body) throws IOException {
        Path temporary = Files.createTempFile(directory, ".identity-", ".new");
        try {
            try (FileChannel output = FileChannel.open(temporary, StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS)) {
                ByteBuffer bytes = ByteBuffer.wrap(body.getBytes(StandardCharsets.US_ASCII));
                while (bytes.hasRemaining()) {
                    if (output.write(bytes) <= 0) throw new IOException("SIGNING_STORE_WRITE_FAILED");
                }
                output.force(true);
            }
            // 应用域可能禁止硬链接。此处已持有跨进程 writer 锁，同目录 move
            // 沿用默认的目标存在即失败语义；不可加 REPLACE_EXISTING 或 ATOMIC_MOVE。
            Files.move(temporary, name);
            syncDirectory(directory);
        } catch (FileAlreadyExistsException existing) {
            throw new InvalidRecord();
        } catch (IOException failed) {
            Log.w(LOG_TAG, "operation=publish-record type=" + failed.getClass().getSimpleName());
            throw failed;
        } finally {
            Files.deleteIfExists(temporary);
        }
    }

    private static void syncDirectory(Path path) throws IOException {
        try {
            FileDescriptor file = Os.open(path.toString(),
                    OsConstants.O_RDONLY | OsConstants.O_NOFOLLOW, 0);
            try {
                if (!OsConstants.S_ISDIR(Os.fstat(file).st_mode)) throw new InvalidRecord();
                Os.fsync(file);
            } finally {
                Os.close(file);
            }
        } catch (ErrnoException error) {
            Log.w(LOG_TAG, "operation=sync-directory errno=" + error.errno);
            throw new IOException("SIGNING_STORE_SYNC_FAILED");
        }
    }

    private static String ready(String digest) {
        return "{\"status\":\"ready\",\"certificateSha256\":\"" + digest + "\"}";
    }
    private static String error(String code) {
        return "{\"status\":\"error\",\"code\":\"" + code + "\"}";
    }
    private static final class Uncertain extends IOException {
        Uncertain() { super("SIGNING_IDENTITY_OUTCOME_UNKNOWN"); }
    }
    private static final class InvalidRecord extends IOException {
        InvalidRecord() { super("SIGNING_IDENTITY_INVALID_RECORD"); }
    }
}
