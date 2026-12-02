package com.aimeta.gamegen.signer;

import java.io.EOFException;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;

/** 冻结 APK 玩家 ZIP 的区段边界和 v2 的分块摘要。 */
final class ApkSections {
    static final long MAX_APK_BYTES = 256L * 1024L * 1024L;
    static final byte[] MAGIC = new byte[] {
        65, 80, 75, 32, 83, 105, 103, 32, 66, 108, 111, 99, 107, 32, 52, 50
    };
    private static final int CHUNK = 1024 * 1024;

    final long size;
    final long central;
    final long eocdOffset;
    final byte[] eocd;

    private ApkSections(long size, long central, long eocdOffset, byte[] eocd) {
        this.size = size;
        this.central = central;
        this.eocdOffset = eocdOffset;
        this.eocd = eocd;
    }

    static ApkSections locate(FileChannel file) throws IOException {
        long size = file.size();
        if (size < 46 || size > MAX_APK_BYTES) throw malformed();
        long end = size - 22;
        byte[] eocd = read(file, end, 22);
        ByteBuffer fields = little(eocd);
        int entries = Short.toUnsignedInt(fields.getShort(10));
        long directory = Integer.toUnsignedLong(fields.getInt(16));
        long bytes = Integer.toUnsignedLong(fields.getInt(12));
        // 共享组装器固定使用单卷 ZIP32，目录后紧邻无注释 EOCD。
        if (fields.getInt(0) != 0x06054b50 || fields.getInt(4) != 0 || fields.getShort(20) != 0
                || entries == 0 || entries != Short.toUnsignedInt(fields.getShort(8))
                || directory < 24 || bytes < entries * 46L || directory > end || bytes != end - directory
                || little(read(file, directory, 4)).getInt() != 0x02014b50) {
            throw malformed();
        }
        return new ApkSections(size, directory, end, eocd);
    }

    boolean containsSigningBlock(FileChannel file) throws IOException {
        return Arrays.equals(MAGIC, read(file, central - MAGIC.length, MAGIC.length));
    }

    byte[] eocdAt(long directory) throws IOException {
        if (directory < 0 || directory > MAX_APK_BYTES) throw malformed();
        byte[] copy = eocd.clone();
        little(copy).putInt(16, (int) directory);
        return copy;
    }

    byte[] signingDigest(FileChannel file, long contentEnd) throws IOException {
        byte[] restored = eocdAt(contentEnd);
        int chunks = chunks(contentEnd) + chunks(eocdOffset - central) + chunks(restored.length);
        MessageDigest finalDigest = sha256();
        finalDigest.update((byte) 0x5a);
        finalDigest.update(littleInt(chunks));
        MessageDigest chunk = sha256();
        byte[] buffer = new byte[CHUNK];
        digestSection(file, 0, contentEnd, finalDigest, chunk, buffer);
        digestSection(file, central, eocdOffset - central, finalDigest, chunk, buffer);
        digestChunk(finalDigest, chunk, restored, restored.length);
        return finalDigest.digest();
    }

    // 独立验签时重建原始未签输入的摘要，避免将另一个作业的 ZIP 绑定到本次签名。
    byte[] unsignedDigest(FileChannel file, long contentEnd) throws IOException {
        byte[] buffer = new byte[CHUNK];
        MessageDigest digest = sha256();
        hashSection(file, 0, contentEnd, digest, buffer);
        hashSection(file, central, eocdOffset - central, digest, buffer);
        digest.update(eocdAt(contentEnd));
        return digest.digest();
    }

    static byte[] fileDigest(FileChannel file) throws IOException {
        MessageDigest digest = sha256();
        hashSection(file, 0, file.size(), digest, new byte[CHUNK]);
        return digest.digest();
    }

    private static void hashSection(FileChannel file, long start, long size, MessageDigest digest, byte[] buffer)
            throws IOException {
        for (long read = 0; read < size; ) {
            int count = (int) Math.min(buffer.length, size - read);
            fill(file, start + read, ByteBuffer.wrap(buffer, 0, count));
            digest.update(buffer, 0, count);
            read += count;
        }
    }

    private static int chunks(long size) {
        return (int) ((size + CHUNK - 1) / CHUNK);
    }

    private static void digestSection(FileChannel file, long start, long size, MessageDigest aggregate,
                                      MessageDigest chunk, byte[] buffer) throws IOException {
        for (long read = 0; read < size; ) {
            int count = (int) Math.min(buffer.length, size - read);
            fill(file, start + read, ByteBuffer.wrap(buffer, 0, count));
            digestChunk(aggregate, chunk, buffer, count);
            read += count;
        }
    }

    private static void digestChunk(MessageDigest aggregate, MessageDigest chunk, byte[] buffer, int count) {
        chunk.update((byte) 0xa5);
        chunk.update(littleInt(count));
        chunk.update(buffer, 0, count);
        aggregate.update(chunk.digest());
    }

    static void copy(FileChannel from, FileChannel to, long start, long size) throws IOException {
        ByteBuffer buffer = ByteBuffer.allocate(CHUNK);
        for (long copied = 0; copied < size; ) {
            int count = (int) Math.min(buffer.capacity(), size - copied);
            ((java.nio.Buffer) buffer).clear();
            ((java.nio.Buffer) buffer).limit(count);
            fill(from, start + copied, buffer);
            ((java.nio.Buffer) buffer).flip();
            write(to, buffer);
            copied += count;
        }
    }

    static void write(FileChannel to, ByteBuffer data) throws IOException {
        while (data.hasRemaining()) {
            if (to.write(data) <= 0) throw new IOException("APK_WRITE_INCOMPLETE");
        }
    }

    static byte[] read(FileChannel file, long start, int length) throws IOException {
        ByteBuffer data = ByteBuffer.allocate(length);
        fill(file, start, data);
        return data.array();
    }

    private static void fill(FileChannel file, long start, ByteBuffer data) throws IOException {
        while (data.hasRemaining()) {
            int count = file.read(data, start + data.position());
            if (count <= 0) throw new EOFException("APK_READ_INCOMPLETE");
        }
    }

    static byte[] littleInt(int value) {
        return ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value).array();
    }

    static ByteBuffer little(byte[] bytes) {
        return ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN);
    }

    static MessageDigest sha256() {
        try {
            return MessageDigest.getInstance("SHA-256");
        } catch (NoSuchAlgorithmException impossible) {
            throw new AssertionError(impossible);
        }
    }

    static IOException malformed() {
        return new IOException("APK_ZIP_LAYOUT_INVALID");
    }
}
