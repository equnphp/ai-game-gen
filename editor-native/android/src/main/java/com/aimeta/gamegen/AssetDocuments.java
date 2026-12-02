package com.aimeta.gamegen;

import android.app.Activity;
import android.content.ClipData;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;
import java.io.*;
import java.nio.file.*;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;

/** 系统选择器持有 URI 授权；工程层只收到私有暂存槽中的文件名。 */
final class AssetDocuments {
    private static final int PICK = 0x4747;
    private static final long FILE_LIMIT = 64L << 20;
    private final Activity activity;
    private final ExecutorService io = Executors.newSingleThreadExecutor();
    private String active;
    private String state;
    private Future<?> copying;
    private boolean closed;
    private boolean awaitingResult;

    AssetDocuments(Activity activity) { this.activity = activity; }

    public synchronized String beginSelection(String id) {
        if (closed || active != null || awaitingResult) return "PICKER_BUSY";
        try {
            if (!UUID.fromString(id).toString().equals(id)) return "INVALID_REQUEST";
        } catch (IllegalArgumentException e) { return "INVALID_REQUEST"; }
        active = id;
        state = "{\"status\":\"pending\"}";
        activity.runOnUiThread(() -> {
            synchronized (this) {
                if (!id.equals(active) || closed) return;
                Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                try { activity.startActivityForResult(intent, PICK); awaitingResult = true; }
                catch (RuntimeException e) { state = "{\"status\":\"unavailable\"}"; }
            }
        });
        return "ok";
    }

    public synchronized String pollSelection(String id) {
        return id.equals(active) ? state : "{\"status\":\"expired\"}";
    }

    synchronized boolean result(int code, int result, Intent intent) {
        if (code != PICK) return false;
        awaitingResult = false;
        if (active == null || closed) return true;
        if (result != Activity.RESULT_OK || intent == null) {
            state = "{\"status\":\"cancelled\"}";
            return true;
        }
        String id = active;
        List<Uri> uris = new ArrayList<>();
        ClipData clip = intent.getClipData();
        if (clip != null && clip.getItemCount() <= 64) {
            for (int i = 0; i < clip.getItemCount(); i++) uris.add(clip.getItemAt(i).getUri());
        } else if (clip == null && intent.getData() != null) uris.add(intent.getData());
        if (uris.isEmpty() || uris.stream().anyMatch(u -> u == null || !"content".equals(u.getScheme()))) {
            state = "{\"status\":\"invalid\"}";
        } else copying = io.submit(() -> stage(id, uris));
        return true;
    }

    private Path slot(String id) { return activity.getFilesDir().toPath().resolve("asset-picker").resolve(id); }

    private String displayName(Uri uri) throws IOException {
        try (Cursor cursor = activity.getContentResolver().query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) {
                String name = cursor.getString(0);
                // 提供方的显示名只允许作为一个段，保留真实文件名和扩展名。
                if (!name.isEmpty() && !name.equals(".") && !name.equals("..")
                        && name.indexOf('/') < 0 && name.indexOf('\\') < 0
                        && name.codePoints().noneMatch(Character::isISOControl)) return name;
            }
        }
        throw new IOException("Invalid document name");
    }

    private void stage(String id, List<Uri> uris) {
        Path directory = slot(id);
        boolean created = false;
        try {
            Files.createDirectories(directory.getParent());
            Files.createDirectory(directory);
            created = true;
            byte[] block = new byte[65536];
            JSONArray names = new JSONArray();
            for (Uri uri : uris) {
                String name = displayName(uri);
                Path item = Files.createDirectory(directory.resolve(Integer.toString(names.length()))).resolve(name);
                try (InputStream in = activity.getContentResolver().openInputStream(uri);
                     OutputStream out = Files.newOutputStream(item, StandardOpenOption.CREATE_NEW)) {
                    if (in == null) throw new IOException("Unreadable document");
                    long count = 0;
                    for (int n; (n = in.read(block)) != -1;) {
                        count += n;
                        if (count > FILE_LIMIT || Thread.currentThread().isInterrupted()) throw new IOException("Copy interrupted or too large");
                        out.write(block, 0, n);
                    }
                }
                names.put(name);
            }
            synchronized (this) {
                if (id.equals(active) && !closed) {
                    state = new JSONObject().put("status", "ready").put("names", names).toString();
                    return;
                }
            }
        } catch (Exception e) {
            synchronized (this) { if (id.equals(active)) state = "{\"status\":\"unreadable\"}"; }
        }
        if (created) discard(directory);
    }

    private static void discard(Path directory) {
        // 默认遍历不跟随链接；只删除本次单一 UUID 槽，从不修改系统选择的文件。
        try {
            Files.walkFileTree(directory, new SimpleFileVisitor<Path>() {
                @Override public FileVisitResult visitFile(Path file, BasicFileAttributes attrs) throws IOException {
                    Files.delete(file); return FileVisitResult.CONTINUE;
                }
                @Override public FileVisitResult postVisitDirectory(Path item, IOException error) throws IOException {
                    if (error != null) throw error;
                    Files.delete(item); return FileVisitResult.CONTINUE;
                }
            });
        } catch (IOException ignored) { /* 未创建的槽无需回收。 */ }
    }

    public synchronized void releaseSelection(String id) {
        if (!id.equals(active)) return;
        active = null;
        if (copying != null) { copying.cancel(true); copying = null; }
        io.execute(() -> discard(slot(id)));
    }

    synchronized void close() {
        closed = true;
        if (active != null) releaseSelection(active);
        io.shutdown();
    }
}
