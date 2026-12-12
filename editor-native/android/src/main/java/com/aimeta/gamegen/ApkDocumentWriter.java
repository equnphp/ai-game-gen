package com.aimeta.gamegen;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.provider.DocumentsContract;
import org.json.JSONObject;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.security.MessageDigest;
import java.util.Locale;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * 把已验签的 APK 写到用户在系统选择器中新建的文档；关闭后按原地址重开，核对长度与摘要。
 * 事件线程只发起选择，写入与读回在独立执行器完成；工单回执保留到进程结束。
 */
final class ApkDocumentWriter {
    private static final int CREATE = 0x4750;
    private static final int TREE_ENTRY_LIMIT = 100000;
    private static final long LIMIT = 268435456L;
    private static final String PENDING = "{\"status\":\"pending\"}";
    // 工单与在途选择器属于进程：Activity 在同一进程内重建后，选择器返回仍能找到原工单。
    private static volatile Activity activity;
    private static final ExecutorService IO = Executors.newSingleThreadExecutor();
    private static final ConcurrentHashMap<String, String> TICKETS = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<String, JSONObject> REQUESTS = new ConcurrentHashMap<>();
    // 旧回执只在原生宿主暂存，不向结果页传输 URI；进程重启后由私有作业库重新登记。
    private static final ConcurrentHashMap<String, JSONObject> LEGACY = new ConcurrentHashMap<>();
    private static String awaiting;

    ApkDocumentWriter(Activity current) { activity = current; }

    private static Activity activity() {
        Activity current = activity;
        if (current == null) throw new IllegalStateException("APK_HOST_UNAVAILABLE");
        return current;
    }

    private static String ticket(String id) { return "{\"ticket\":\"" + id + "\"}"; }

    private static String failed(String code) { return failed(code, null); }

    /** 目的地一经确定就随失败回执保留：外部文档可能已部分或完整写出，调用方据此对账。 */
    private static String failed(String code, String locator) {
        try {
            JSONObject body = new JSONObject().put("status", "failed").put("code", code);
            if (locator != null && !locator.isEmpty()) body.put("grantLocator", locator);
            return body.toString();
        } catch (Exception invalid) {
            return "{\"status\":\"failed\",\"code\":\"" + code + "\"}";
        }
    }

    private static String hex(byte[] bytes) {
        StringBuilder text = new StringBuilder();
        for (byte value : bytes) text.append(String.format(Locale.ROOT, "%02x", value & 0xff));
        return text.toString();
    }

    private static String digest(Path path) throws Exception {
        if (Files.size(path) > LIMIT) throw new IOException("APK_SIZE_LIMIT");
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        try (InputStream input = Files.newInputStream(path, LinkOption.NOFOLLOW_LINKS)) {
            byte[] block = new byte[65536];
            for (int n; (n = input.read(block)) != -1; ) digest.update(block, 0, n);
        }
        return "sha256:" + hex(digest.digest());
    }

    // 只能访问应用私有根内的规范路径，逐层拒绝符号链接；与签名作业使用同一范围。
    private static Path privateFile(Activity context, String text) throws IOException {
        Path path = Paths.get(text);
        if (!path.isAbsolute() || !path.equals(path.normalize())) throw new IOException("APK_SLOT_INVALID");
        Path canonical = path.toFile().getCanonicalFile().toPath();
        Path root = null;
        for (java.io.File directory : new java.io.File[]{context.getNoBackupFilesDir(), context.getCacheDir()}) {
            Path candidate = directory.getCanonicalFile().toPath();
            if (canonical.startsWith(candidate) && !canonical.equals(candidate)) { root = candidate; break; }
        }
        if (root == null || !path.equals(canonical) || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) {
            throw new IOException("APK_SLOT_INVALID");
        }
        Path current = root;
        for (Path part : root.relativize(path)) {
            current = current.resolve(part);
            if (Files.isSymbolicLink(current)) throw new IOException("APK_SLOT_INVALID");
        }
        return path;
    }

    // 默认文件名只保留安全字符；用户可在选择器里改名。
    private static String title(String suggested) {
        // 保留中文等多语言名称，只替换路径分隔符和文件名禁用字符。
        String name = suggested.replaceAll("[\\p{Cntrl}/\\\\:*?\"<>|]", "_");
        while (name.startsWith(".") || name.startsWith("-")) name = name.substring(1);
        // 空名或只含前导标点时使用可见名称，避免生成隐藏的“.apk”。
        if (name.isEmpty()) name = "game";
        if (name.codePointCount(0, name.length()) > 120) name = name.substring(0, name.offsetByCodePoints(0, 120));
        if (!name.endsWith(".apk")) name = name + ".apk";
        return name;
    }

    /** 先持久化意图，再请用户选择本机可写目录。 */
    synchronized String begin(Activity caller, String request) {
        final String id;
        try {
            id = new JSONObject(request).getString("effectId");
            if (!UUID.fromString(id).toString().equals(id) || TICKETS.putIfAbsent(id, PENDING) != null) return "{\"error\":\"SAF_EFFECT_INVALID\"}";
        } catch (Exception invalid) { return "{\"error\":\"SAF_EFFECT_INVALID\"}"; }
        if (awaiting != null) {
            TICKETS.put(id, failed("SAF_PICKER_BUSY"));
            return ticket(id);
        }
        try {
            JSONObject body = new JSONObject(request);
            Path signed = privateFile(caller, body.getString("signedPath"));
            String expectedSha = body.getString("expectedSha256");
            long expectedBytes = body.getLong("expectedBytes");
            // 事件线程只做路径与长度核对；内容摘要在独立执行器里、写出之前计算。
            if (!expectedSha.matches("sha256:[0-9a-f]{64}") || expectedBytes <= 0 || expectedBytes > LIMIT
                    || Files.size(signed) != expectedBytes) {
                TICKETS.put(id, failed("SAF_SOURCE_MISMATCH"));
                return ticket(id);
            }
            body.put("signedPath", signed.toString());
            REQUESTS.put(id, body);
            awaiting = id;
            final Activity current = activity();
            IO.submit(() -> {
              try { recordIntent(id, body); }
              catch (Exception failure) {
                synchronized (ApkDocumentWriter.class) {
                    if (id.equals(awaiting)) awaiting = null;
                    REQUESTS.remove(id);
                    TICKETS.put(id, failed("SAF_JOURNAL_FAILED"));
                }
                return;
              }
              current.runOnUiThread(() -> {
                synchronized (ApkDocumentWriter.class) {
                    if (!id.equals(awaiting)) return;
                    Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
                            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                                    | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION | Intent.FLAG_GRANT_PREFIX_URI_PERMISSION);
                    try {
                        current.startActivityForResult(intent, CREATE);
                    } catch (RuntimeException unavailable) {
                        awaiting = null;
                        REQUESTS.remove(id);
                        TICKETS.put(id, failed("SAF_UNAVAILABLE"));
                    }
                }
              });
            });
        } catch (Exception invalid) {
            if (id.equals(awaiting)) {
                awaiting = null;
                REQUESTS.remove(id);
            }
            TICKETS.put(id, failed("SAF_REQUEST_INVALID"));
        }
        return ticket(id);
    }

    /** 选择器返回：取消没有任何效果；其余结果在写入并读回后回执。 */
    synchronized boolean result(int code, int result, Intent data) {
        if (code != CREATE) return false;
        String id = awaiting;
        awaiting = null;
        if (id == null) return true;
        Uri uri = data == null ? null : data.getData();
        if (result == Activity.RESULT_CANCELED) {
            REQUESTS.remove(id);
            TICKETS.put(id, failed("SAF_CANCELLED"));
            return true;
        }
        if (result != Activity.RESULT_OK || uri == null || !"content".equals(uri.getScheme()) || !DocumentsContract.isTreeUri(uri)) {
            REQUESTS.remove(id);
            TICKETS.put(id, failed("SAF_TREE_INVALID"));
            return true;
        }
        JSONObject body = REQUESTS.remove(id);
        // 记录、同步和写出在同一个 IO 队列串行进行，Activity 回调不等待磁盘。
        int flags = data.getFlags();
        IO.submit(() -> createInTree(id, body, uri, flags));
        return true;
    }

    // 仅接受系统外部存储 provider 的主存储子目录；不推断第三方云 provider 可离线。
    private static Uri checkedTree(Uri tree, int flags) throws Exception {
        if (!"com.android.externalstorage.documents".equals(tree.getAuthority())) throw new IOException("SAF_PROVIDER_UNSUPPORTED");
        android.content.pm.ProviderInfo provider = activity().getPackageManager().resolveContentProvider(tree.getAuthority(), 0);
        if (provider == null || !"com.android.externalstorage".equals(provider.packageName) || provider.applicationInfo == null ||
                (provider.applicationInfo.flags & (android.content.pm.ApplicationInfo.FLAG_SYSTEM | android.content.pm.ApplicationInfo.FLAG_UPDATED_SYSTEM_APP)) == 0) {
            throw new IOException("SAF_PROVIDER_UNSUPPORTED");
        }
        int mode = Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
        if ((flags & mode) != mode || (flags & Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION) == 0) throw new IOException("SAF_TREE_PERMISSION_REQUIRED");
        String treeId = DocumentsContract.getTreeDocumentId(tree);
        if (!treeId.startsWith("primary:") || treeId.length() <= "primary:".length()) throw new IOException("SAF_TREE_SUBDIRECTORY_REQUIRED");
        for (String segment : treeId.substring("primary:".length()).split("/", -1)) {
            if (segment.isEmpty() || segment.equals(".") || segment.equals("..") || segment.indexOf('\\') >= 0) throw new IOException("SAF_TREE_INVALID");
        }
        try { activity().getContentResolver().takePersistableUriPermission(tree, mode); }
        catch (SecurityException | UnsupportedOperationException error) { throw new IOException("SAF_TREE_PERMISSION_REQUIRED"); }
        boolean persistent = false;
        for (android.content.UriPermission grant : activity().getContentResolver().getPersistedUriPermissions()) {
            if (tree.equals(grant.getUri()) && grant.isReadPermission() && grant.isWritePermission()) persistent = true;
        }
        if (!persistent) throw new IOException("SAF_TREE_PERMISSION_REQUIRED");
        Uri directory = DocumentsContract.buildDocumentUriUsingTree(tree, treeId);
        try (android.database.Cursor cursor = activity().getContentResolver().query(directory,
                new String[]{DocumentsContract.Document.COLUMN_MIME_TYPE, DocumentsContract.Document.COLUMN_FLAGS}, null, null, null)) {
            if (cursor == null || !cursor.moveToFirst()) throw new IOException("SAF_TREE_UNAVAILABLE");
            String mime = cursor.getString(cursor.getColumnIndexOrThrow(DocumentsContract.Document.COLUMN_MIME_TYPE));
            int supported = cursor.getInt(cursor.getColumnIndexOrThrow(DocumentsContract.Document.COLUMN_FLAGS));
            if (!DocumentsContract.Document.MIME_TYPE_DIR.equals(mime)) throw new IOException("SAF_TREE_INVALID");
            if ((supported & DocumentsContract.Document.FLAG_DIR_SUPPORTS_CREATE) == 0) throw new IOException("SAF_TREE_CREATE_UNSUPPORTED");
        }
        return directory;
    }

    private static void createInTree(String id, JSONObject body, Uri tree, int flags) {
        Uri created = null;
        boolean createAttempted = false;
        try {
            Uri directory = checkedTree(tree, flags);
            Path signed = privateFile(activity(), body.getString("signedPath"));
            if (Files.size(signed) != body.getLong("expectedBytes") || !digest(signed).equals(body.getString("expectedSha256"))) {
                throw new IOException("SAF_SOURCE_MISMATCH");
            }
            String name = title(body.optString("suggestedName", "game.apk"));
            String treeId = DocumentsContract.getTreeDocumentId(tree);
            Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, treeId);
            java.util.Set<String> existing = new java.util.HashSet<>();
            try (android.database.Cursor cursor = activity().getContentResolver().query(children,
                    new String[]{DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME}, null, null, null)) {
                if (cursor == null) throw new IOException("SAF_TREE_UNAVAILABLE");
                int idColumn = cursor.getColumnIndexOrThrow(DocumentsContract.Document.COLUMN_DOCUMENT_ID);
                int nameColumn = cursor.getColumnIndexOrThrow(DocumentsContract.Document.COLUMN_DISPLAY_NAME);
                while (cursor.moveToNext()) {
                    if (existing.size() >= TREE_ENTRY_LIMIT) throw new IOException("SAF_TREE_LIMIT");
                    String previousId = cursor.getString(idColumn);
                    if (previousId == null || !existing.add(previousId)) throw new IOException("SAF_TREE_INVALID");
                    if (name.equals(cursor.getString(nameColumn))) throw new IOException("SAF_NAME_EXISTS");
                }
            }
            // 发布后的直属文档检查也受同一目录上限约束，已满目录不能再创建。
            if (existing.size() >= TREE_ENTRY_LIMIT) throw new IOException("SAF_TREE_LIMIT");
            // 创建前持久化原 effect，进程中断不能按名称猜测结果。
            recordDestination(id, body, tree, null, "create_pending", flags);
            createAttempted = true;
            created = DocumentsContract.createDocument(activity().getContentResolver(), directory,
                    "application/vnd.android.package-archive", name);
            if (created == null) throw new IOException("SAF_CREATE_UNKNOWN");
            // 取得 URI 立即登记；随后任何验证失败都保留目标，绝不删除。
            recordDestination(id, body, tree, created, "selected", flags);
            String createdId = DocumentsContract.getDocumentId(created);
            if (existing.contains(createdId)) throw new IOException("SAF_CREATE_EXISTING_DOCUMENT");
            if (!containsDirectDocument(activity(), tree, created)) throw new IOException("SAF_CREATE_OUTSIDE_TREE");
            try (android.database.Cursor cursor = activity().getContentResolver().query(created,
                    new String[]{DocumentsContract.Document.COLUMN_DISPLAY_NAME}, null, null, null)) {
                if (cursor == null || !cursor.moveToFirst()) throw new IOException("SAF_CREATE_UNKNOWN");
                if (!name.equals(cursor.getString(cursor.getColumnIndexOrThrow(DocumentsContract.Document.COLUMN_DISPLAY_NAME)))) throw new IOException("SAF_CREATED_NAME_MISMATCH");
            }
            recordDestination(id, body, tree, created, "owned", flags);
            body.put("treeScopeHash", "sha256:" + hex(MessageDigest.getInstance("SHA-256")
                    .digest(tree.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8))));
            write(id, body, created, name);
        } catch (Exception failure) {
            String message = failure instanceof SecurityException ? "SAF_AUTHORIZATION_EXPIRED" : failure instanceof IOException ? failure.getMessage() : null;
            String code = createAttempted && created == null ? "SAF_CREATE_UNKNOWN" :
                    message != null && message.matches("SAF_[A-Z_]+") ? message : "SAF_TREE_UNAVAILABLE";
            fail(id, code, created);
        }
    }

    // 在启动系统选择器前固定意图；每个作业独占一份记录。
    private static void recordIntent(String ticketId, JSONObject body) throws Exception {
        if (body == null) throw new IOException("SAF_JOURNAL_INVALID");
        String jobId = body.getString("jobId");
        if (!UUID.fromString(jobId).toString().equals(jobId)) {
            throw new IOException("SAF_JOURNAL_INVALID");
        }
        Path root = activity().getNoBackupFilesDir().toPath().resolve("apk-saf-recovery");
        Files.createDirectories(root);
        if (Files.isSymbolicLink(root) || !Files.isDirectory(root, LinkOption.NOFOLLOW_LINKS)) {
            throw new IOException("SAF_JOURNAL_INVALID");
        }
        Path job = root.resolve(jobId);
        Files.createDirectory(job);
        JSONObject record = new JSONObject()
                .put("schema", "gg-apk-saf-private-destination/1")
                .put("jobId", jobId).put("effectId", ticketId)
                .put("attempt", body.getLong("attempt"))
                .put("expectedSha256", body.getString("expectedSha256"))
                .put("expectedBytes", body.getLong("expectedBytes"))
                .put("state", "intent");
        writeJournal(root, job, record);
    }

    // 更新同一 effect 的私有记录；创建前必须持久标记，返回 URI 后先记所有权再写出。
    private static void recordDestination(String ticketId, JSONObject body, Uri tree, Uri document, String state, int flags) throws Exception {
        if (body == null || tree.toString().length() > 8192 || (document != null && document.toString().length() > 8192)) throw new IOException("SAF_JOURNAL_INVALID");
        String jobId = body.getString("jobId");
        if (!UUID.fromString(jobId).toString().equals(jobId)) throw new IOException("SAF_JOURNAL_INVALID");
        Path root = activity().getNoBackupFilesDir().toPath().resolve("apk-saf-recovery");
        Path job = root.resolve(jobId);
        Path path = job.resolve("destination.json");
        if (Files.isSymbolicLink(root) || Files.isSymbolicLink(job) || Files.isSymbolicLink(path)
                || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS) || Files.size(path) > 16384) {
            throw new IOException("SAF_JOURNAL_INVALID");
        }
        JSONObject record = new JSONObject(new String(Files.readAllBytes(path), java.nio.charset.StandardCharsets.UTF_8));
        String prior = record.getString("state");
        if (!jobId.equals(record.getString("jobId")) || !ticketId.equals(record.getString("effectId"))
                || body.getLong("attempt") != record.getLong("attempt")
                || !("intent".equals(prior) && "create_pending".equals(state)
                     || "create_pending".equals(prior) && "selected".equals(state)
                     || "selected".equals(prior) && "owned".equals(state) && document != null
                        && document.toString().equals(record.optString("uri")))
                || !body.getString("expectedSha256").equals(record.getString("expectedSha256"))
                || body.getLong("expectedBytes") != record.getLong("expectedBytes")) {
            throw new IOException("SAF_JOURNAL_MISMATCH");
        }
        record.put("treeUri", tree.toString()).put("returnedFlags", flags)
                .put("treeScopeHash", "sha256:" + hex(MessageDigest.getInstance("SHA-256")
                        .digest(tree.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8))))
                .put("safeName", title(body.optString("suggestedName", "game.apk")))
                .put("persistablePermissionTaken", true).put("state", state);
        if (document != null) record.put("uri", document.toString());
        writeJournal(root, job, record);
    }

    private static void writeJournal(Path root, Path job, JSONObject record) throws Exception {
        android.util.AtomicFile journal = new android.util.AtomicFile(job.resolve("destination.json").toFile());
        java.io.FileOutputStream output = null;
        try {
            output = journal.startWrite();
            byte[] expected = record.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8);
            output.write(expected);
            output.getFD().sync();
            journal.finishWrite(output);
            output = null;
            // finishWrite 不返回成功标志；重开并逐字节比较，失败时绝不继续外部效果。
            try (java.io.FileInputStream input = journal.openRead(); java.io.ByteArrayOutputStream actual = new java.io.ByteArrayOutputStream()) {
                byte[] buffer = new byte[4096];
                for (int n; (n = input.read(buffer)) != -1;) {
                    actual.write(buffer, 0, n);
                    if (actual.size() > expected.length) throw new IOException("SAF_JOURNAL_READBACK_MISMATCH");
                }
                if (!java.util.Arrays.equals(expected, actual.toByteArray())) throw new IOException("SAF_JOURNAL_READBACK_MISMATCH");
            }
            // 原子文件落盘后同步目录项，不能把未持久记录当作已安全取得 URI。
            for (Path directory : new Path[]{job, root, root.getParent()}) {
                java.io.FileDescriptor descriptor = android.system.Os.open(directory.toString(),
                        android.system.OsConstants.O_RDONLY, 0);
                try { android.system.Os.fsync(descriptor); }
                finally { android.system.Os.close(descriptor); }
            }
        } catch (Exception failure) {
            if (output != null) journal.failWrite(output);
            throw failure;
        }
    }

    // 仅对完成同一 URI 摘要读回的记录标记 verified，避免打开部分写出的文件。
    private static void markVerified(String jobId, Uri uri, String sha, long bytes) throws Exception {
        Path root = activity().getNoBackupFilesDir().toPath().resolve("apk-saf-recovery");
        Path job = root.resolve(jobId);
        Path path = job.resolve("destination.json");
        if (Files.isSymbolicLink(root) || Files.isSymbolicLink(job) || Files.isSymbolicLink(path)
                || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS) || Files.size(path) > 16384) {
            throw new IOException("SAF_JOURNAL_INVALID");
        }
        JSONObject record = new JSONObject(new String(Files.readAllBytes(path), java.nio.charset.StandardCharsets.UTF_8));
        if (!jobId.equals(record.getString("jobId")) || !"owned".equals(record.getString("state")) || !uri.toString().equals(record.getString("uri"))
                || !sha.equals(record.getString("expectedSha256")) || bytes != record.getLong("expectedBytes")) {
            throw new IOException("SAF_JOURNAL_MISMATCH");
        }
        record.put("state", "verified");
        writeJournal(root, job, record);
    }

    // URI 只在宿主内部解析，结果页通过作业 ID 发起经读回验证的打开动作。
    static Uri verifiedDestination(Activity context, String jobId) throws Exception {
        if (!UUID.fromString(jobId).toString().equals(jobId)) throw new IOException("SAF_JOURNAL_INVALID");
        Path root = context.getNoBackupFilesDir().toPath().resolve("apk-saf-recovery");
        Path job = root.resolve(jobId);
        Path path = job.resolve("destination.json");
        if (Files.isSymbolicLink(root) || Files.isSymbolicLink(job) || Files.isSymbolicLink(path)
                || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS) || Files.size(path) > 16384) {
            throw new IOException("SAF_JOURNAL_INVALID");
        }
        JSONObject record = new JSONObject(new String(Files.readAllBytes(path), java.nio.charset.StandardCharsets.UTF_8));
        if (!jobId.equals(record.getString("jobId")) || !"verified".equals(record.getString("state"))) {
            throw new IOException("SAF_JOURNAL_INVALID");
        }
        Uri uri = Uri.parse(record.getString("uri"));
        if (!"content".equals(uri.getScheme())) throw new IOException("SAF_JOURNAL_INVALID");
        return uri;
    }

    static String registerLegacy(String payload) {
        try {
            JSONObject row = new JSONObject(payload);
            String job = row.getString("jobId");
            if (!UUID.fromString(job).toString().equals(job)) return "legacy_invalid";
            Uri uri = Uri.parse(row.getString("uri"));
            if (!"content".equals(uri.getScheme()) || uri.toString().length() > 8192) return "legacy_invalid";
            if (!row.getString("sha256").matches("sha256:[0-9a-f]{64}") || row.getLong("bytes") <= 0 || row.getLong("bytes") > LIMIT) return "legacy_invalid";
            LEGACY.put(job, row);
            return "legacy";
        } catch (Exception failure) { return "legacy_invalid"; }
    }

    static Uri legacyDestination(String jobId) {
        JSONObject row = LEGACY.get(jobId);
        return row == null ? null : Uri.parse(row.optString("uri"));
    }

    private static void verifyDocument(Activity caller, Uri uri, String sha, long bytes) throws Exception {
        if (bytes <= 0 || bytes > LIMIT || !sha.matches("sha256:[0-9a-f]{64}")) throw new IOException("SAF_JOURNAL_INVALID");
        MessageDigest hash = MessageDigest.getInstance("SHA-256");
        long length = 0;
        try (InputStream input = caller.getContentResolver().openInputStream(uri)) {
            if (input == null) throw new IOException("SAF_OPEN_UNAVAILABLE");
            byte[] buffer = new byte[65536];
            for (int n; (n = input.read(buffer)) != -1;) {
                length += n;
                if (length > LIMIT || length > bytes) throw new IOException("SAF_OPEN_CONTENT_CHANGED");
                hash.update(buffer, 0, n);
            }
        }
        if (length != bytes || !("sha256:" + hex(hash.digest())).equals(sha)) throw new IOException("SAF_OPEN_CONTENT_CHANGED");
    }

    // 查询同一提供方授权树的直属文档 ID，兼容 API 26–28，并排除同名或更深层文档。
    private static boolean containsDirectDocument(Activity caller, Uri tree, Uri document) throws IOException {
        if (!"content".equals(document.getScheme()) || tree.getAuthority() == null
                || !tree.getAuthority().equals(document.getAuthority())) return false;
        String expectedId = DocumentsContract.getDocumentId(document);
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree));
        try (android.database.Cursor cursor = caller.getContentResolver().query(children,
                new String[]{DocumentsContract.Document.COLUMN_DOCUMENT_ID}, null, null, null)) {
            if (cursor == null) throw new IOException("SAF_TREE_UNAVAILABLE");
            int idColumn = cursor.getColumnIndexOrThrow(DocumentsContract.Document.COLUMN_DOCUMENT_ID);
            int entries = 0;
            boolean found = false;
            while (cursor.moveToNext()) {
                if (++entries > TREE_ENTRY_LIMIT) throw new IOException("SAF_TREE_LIMIT");
                String id = cursor.getString(idColumn);
                if (id == null) throw new IOException("SAF_TREE_INVALID");
                if (expectedId.equals(id)) {
                    if (found) throw new IOException("SAF_TREE_INVALID");
                    found = true;
                }
            }
            return found;
        }
    }

    private static void requireTreeGrant(Activity caller, Uri tree, Uri document) throws Exception {
        boolean granted = false;
        for (android.content.UriPermission grant : caller.getContentResolver().getPersistedUriPermissions()) {
            if (tree.equals(grant.getUri()) && grant.isReadPermission()) granted = true;
        }
        if (!granted) throw new IOException("SAF_AUTHORIZATION_EXPIRED");
        if (!containsDirectDocument(caller, tree, document)) throw new IOException("SAF_DESTINATION_UNVERIFIED");
    }

    // 只按原 effect 和原 URI 对账；未取得 URI 时保持未知，绝不按名称搜索。
    static String beginReconcile(Activity caller, String request) {
        String ticket = UUID.randomUUID().toString();
        TICKETS.put(ticket, PENDING);
        IO.submit(() -> {
            try {
                JSONObject expected = new JSONObject(request);
                String jobId = expected.getString("jobId");
                if (!UUID.fromString(jobId).toString().equals(jobId)) throw new IOException("SAF_LOCATOR_INVALID");
                Path root = caller.getNoBackupFilesDir().toPath().resolve("apk-saf-recovery");
                Path job = root.resolve(jobId), path = job.resolve("destination.json");
                if (Files.isSymbolicLink(root) || Files.isSymbolicLink(job) || Files.isSymbolicLink(path)
                        || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS) || Files.size(path) > 16384) throw new IOException("SAF_JOURNAL_INVALID");
                JSONObject row = new JSONObject(new String(Files.readAllBytes(path), java.nio.charset.StandardCharsets.UTF_8));
                if (!jobId.equals(row.getString("jobId")) || !expected.getString("effectId").equals(row.getString("effectId"))
                        || expected.getLong("attempt") != row.getLong("attempt")
                        || !expected.getString("signedApkSha256").equals(row.getString("expectedSha256"))
                        || expected.getLong("signedApkBytes") != row.getLong("expectedBytes")) throw new IOException("SAF_JOURNAL_MISMATCH");
                String state = row.getString("state");
                // 选择器可能仍在途；intent 本身不能证明原 effect 已终止。
                if ("intent".equals(state)) throw new IOException("SAF_EFFECT_IN_FLIGHT_OR_UNKNOWN");
                if ("create_pending".equals(state)) throw new IOException("SAF_CREATE_UNKNOWN");
                if ("selected".equals(state)) throw new IOException("SAF_OWNERSHIP_UNPROVEN");
                if (!"owned".equals(state) && !"verified".equals(state)) throw new IOException("SAF_JOURNAL_INVALID");
                Uri uri = Uri.parse(row.getString("uri")), tree = Uri.parse(row.getString("treeUri"));
                String sha = row.getString("expectedSha256"), effect = row.getString("effectId");
                long bytes = row.getLong("expectedBytes");
                requireTreeGrant(caller, tree, uri);
                verifyDocument(caller, uri, sha, bytes);
                if (!"verified".equals(state)) markVerified(jobId, uri, sha, bytes);
                TICKETS.put(ticket, new JSONObject().put("status", "done").put("reply", new JSONObject()
                        .put("ok", true).put("state", "verified").put("effectId", effect).put("attempt", row.getLong("attempt"))
                        .put("outputScopeHash", row.getString("treeScopeHash"))
                        .put("documentIdentity", new JSONObject().put("name", row.getString("safeName")).put("bytes", bytes))
                        .put("readbackSha256", sha).put("readbackBytes", bytes)).toString());
            } catch (Exception failure) {
                String message = failure instanceof SecurityException ? "SAF_AUTHORIZATION_EXPIRED" : failure instanceof IOException ? failure.getMessage() : null;
                fail(ticket, message != null && message.matches("SAF_[A-Z_]+") ? message : "SAF_RECONCILE_UNAVAILABLE", null);
            }
        });
        return ticket(ticket);
    }

    // 打开前在 IO 线程按原 URI 再核对授权及完整摘要；UI 只持有工单号。
    static String beginOpen(Activity caller, String jobId) {
        String ticket = UUID.randomUUID().toString();
        TICKETS.put(ticket, PENDING);
        IO.submit(() -> {
            try {
                if (!UUID.fromString(jobId).toString().equals(jobId)) throw new IOException("SAF_LOCATOR_INVALID");
                JSONObject row;
                boolean legacy;
                try {
                    Uri current = verifiedDestination(caller, jobId);
                    Path path = caller.getNoBackupFilesDir().toPath().resolve("apk-saf-recovery").resolve(jobId).resolve("destination.json");
                    row = new JSONObject(new String(Files.readAllBytes(path), java.nio.charset.StandardCharsets.UTF_8));
                    if (!current.toString().equals(row.getString("uri"))) throw new IOException("SAF_JOURNAL_MISMATCH");
                    legacy = false;
                } catch (Exception missing) {
                    Path path = caller.getNoBackupFilesDir().toPath().resolve("apk-saf-recovery").resolve(jobId).resolve("destination.json");
                    if (Files.exists(path, LinkOption.NOFOLLOW_LINKS)) throw new IOException("SAF_DESTINATION_UNVERIFIED");
                    row = LEGACY.get(jobId);
                    if (row == null) throw new IOException("SAF_HISTORICAL_UNAVAILABLE");
                    legacy = true;
                }
                Uri uri = Uri.parse(row.getString("uri"));
                String sha = legacy ? row.getString("sha256") : row.getString("expectedSha256");
                long bytes = legacy ? row.getLong("bytes") : row.getLong("expectedBytes");
                int mode = Intent.FLAG_GRANT_READ_URI_PERMISSION;
                if (legacy) {
                    if (caller.checkUriPermission(uri, android.os.Process.myPid(), android.os.Process.myUid(), mode) != android.content.pm.PackageManager.PERMISSION_GRANTED) throw new IOException("SAF_AUTHORIZATION_EXPIRED");
                } else {
                    Uri tree = Uri.parse(row.getString("treeUri"));
                    requireTreeGrant(caller, tree, uri);
                }
                verifyDocument(caller, uri, sha, bytes);
                caller.runOnUiThread(() -> {
                    try {
                        Intent open = new Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
                                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                        if (open.resolveActivity(caller.getPackageManager()) == null) { fail(ticket, "SAF_OPEN_UNAVAILABLE", null); return; }
                        caller.startActivity(open);
                        TICKETS.put(ticket, new JSONObject().put("status", "done")
                                .put("reply", new JSONObject().put("ok", true).put("state", "opened")).toString());
                    } catch (Exception failure) { fail(ticket, "SAF_OPEN_UNAVAILABLE", null); }
                });
            } catch (Exception failure) {
                String message = failure instanceof SecurityException ? "SAF_AUTHORIZATION_EXPIRED" : failure instanceof IOException ? failure.getMessage() : null;
                fail(ticket, message != null && message.matches("SAF_[A-Z_]+") ? message : "SAF_OPEN_UNAVAILABLE", null);
            }
        });
        return ticket(ticket);
    }

    // 只报告授权状态，不把真实 URI 返给调用方；记录存在不代表授权仍有效。
    static String destinationStatus(Activity context, String jobId) {
        try {
            if (!UUID.fromString(jobId).toString().equals(jobId)) return "unavailable";
            Uri uri;
            String kind;
            try {
                uri = verifiedDestination(context, jobId);
                kind = "current_verified";
            } catch (Exception missing) {
                Path record = context.getNoBackupFilesDir().toPath().resolve("apk-saf-recovery")
                        .resolve(jobId).resolve("destination.json");
                if (Files.exists(record, LinkOption.NOFOLLOW_LINKS)) return "current_unverified";
                uri = legacyDestination(jobId);
                if (uri == null) return "historical_unavailable";
                kind = "historical";
            }
            int mode = Intent.FLAG_GRANT_READ_URI_PERMISSION;
            if (context.checkUriPermission(uri, android.os.Process.myPid(), android.os.Process.myUid(), mode) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
                return "authorization_expired";
            }
            return kind;
        } catch (Exception failure) { return "unavailable"; }
    }

    /** 只查询本类的工单；不属于本类时返回 null，由调用方继续查询其它工单。 */
    String poll(String id) {
        if (id == null || !id.matches("[0-9a-f-]{36}")) return null;
        return TICKETS.get(id);
    }

    void close() { }

    private static synchronized void fail(String id, String code, Uri destination) {
        TICKETS.put(id, failed(code, destination == null ? null : destination.toString()));
    }

    private static void write(String id, JSONObject body, Uri uri, String name) {
        try {
            Path signed = privateFile(activity(), body.getString("signedPath"));
            String expectedSha = body.getString("expectedSha256");
            long expectedBytes = body.getLong("expectedBytes");
            if (Files.size(signed) != expectedBytes || !digest(signed).equals(expectedSha)) {
                // 目标已创建：即使没有写入字节，也不能再称无外部效果。
                fail(id, "SAF_SOURCE_CHANGED_AFTER_CREATE", uri);
                return;
            }
            long written = 0;
            byte[] block = new byte[65536];
            try (InputStream in = Files.newInputStream(signed, LinkOption.NOFOLLOW_LINKS);
                 OutputStream out = activity().getContentResolver().openOutputStream(uri, "wt")) {
                if (out == null) throw new IOException("SAF_WRITE_FAILED");
                for (int n; (n = in.read(block)) != -1; ) {
                    out.write(block, 0, n);
                    written += n;
                }
                out.flush();
            }
            // 关闭后按原地址重开读回：长度与摘要都必须等于验签阶段的产物。
            MessageDigest digest = MessageDigest.getInstance("SHA-256");
            long total = 0;
            try (InputStream in = activity().getContentResolver().openInputStream(uri)) {
                if (in == null) throw new IOException("SAF_READBACK_FAILED");
                for (int n; (n = in.read(block)) != -1; ) {
                    total += n;
                    digest.update(block, 0, n);
                }
            }
            String sha = "sha256:" + hex(digest.digest());
            if (written != expectedBytes || total != expectedBytes || !sha.equals(expectedSha)) {
                fail(id, "SAF_READBACK_MISMATCH", uri);
                return;
            }
            markVerified(body.getString("jobId"), uri, sha, total);
            // 文件名已在创建后向提供方核对；回执不从 URI 的文档 ID 推断名称。
            JSONObject identity = new JSONObject().put("uri", uri.toString()).put("name", name).put("bytes", total);
            JSONObject reply = new JSONObject().put("ok", true)
                    .put("grantLocator", uri.toString())
                    .put("outputScopeHash", body.getString("treeScopeHash"))
                    .put("documentIdentity", identity)
                    .put("readbackSha256", sha)
                    .put("readbackBytes", total);
            TICKETS.put(id, new JSONObject().put("status", "done").put("reply", reply).toString());
        } catch (Exception failure) {
            fail(id, failure instanceof SecurityException ? "SAF_AUTHORIZATION_EXPIRED" : "SAF_WRITE_FAILED", uri);
        }
    }
}
