package com.aimeta.gamegen;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.system.Os;
import android.system.OsConstants;
import android.system.StructStat;

import java.io.File;
import java.io.FileDescriptor;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.security.KeyStore;
import java.util.Arrays;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** 仅在应用私有 no-backup 目录保存经设备密钥加密的凭据。 */
final class MobileCodeSecret {
    // 每个供应商独占密文和 Keystore 别名，升级时不迁移、探测或覆盖旧供应商的口令。
    private static final String ALIAS = "gamegen.mobilecode.ark.v1";
    private static final String STORED = "gg-ark-secret.v1";
    private static final byte[] MAGIC = { 'G', 'G', 'S', 'E', 'C', '0', '0', '1' };
    private static final int MAX_KEY = 8192;
    private static final int IV_SIZE = 12;
    private static final int TAG_SIZE = 16;
    private static final int MAX_RECORD = MAGIC.length + IV_SIZE + MAX_KEY + TAG_SIZE;

    private MobileCodeSecret() {}

    private static boolean valid(byte[] value) {
        if (value == null || value.length == 0 || value.length > MAX_KEY) return false;
        for (byte b : value) {
            int c = b & 0xff;
            if (c < 0x21 || c > 0x7e) return false;
        }
        return true;
    }

    // 不跟随链接，按实际读入字节而非文件声明大小执行上限检查。
    private static byte[] read(File file, int limit) throws Exception {
        FileDescriptor fd = Os.open(file.getAbsolutePath(),
                OsConstants.O_RDONLY | OsConstants.O_CLOEXEC | OsConstants.O_NOFOLLOW, 0);
        try (FileInputStream in = new FileInputStream(fd)) {
            StructStat stat = Os.fstat(fd);
            if (!OsConstants.S_ISREG(stat.st_mode) || stat.st_size < 0 || stat.st_size > limit) {
                throw new IOException("invalid input");
            }
            byte[] buffer = new byte[limit + 1];
            try {
                int total = 0;
                while (total < buffer.length) {
                    int count = in.read(buffer, total, buffer.length - total);
                    if (count == -1) break;
                    if (count == 0) throw new IOException("read stalled");
                    total += count;
                }
                if (total > limit) throw new IOException("input too large");
                return Arrays.copyOf(buffer, total);
            } finally {
                Arrays.fill(buffer, (byte) 0);
            }
        } finally {
            // Android 由调用方拥有传入 FileInputStream 的文件描述符。
            if (fd.valid()) Os.close(fd);
        }
    }

    private static SecretKey key(boolean create) throws Exception {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        java.security.Key existing = store.getKey(ALIAS, null);
        if (existing != null) {
            if (!(existing instanceof SecretKey)) throw new IOException("invalid key");
            return (SecretKey) existing;
        }
        if (!create) return null;
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build());
        return generator.generateKey();
    }

    static synchronized boolean save(Context context, byte[] plain) {
        if (context == null) return false;
        File root = context.getNoBackupFilesDir();
        if (root == null) return false;
        byte[] encrypted = null;
        Path temporary = null;
        boolean saved = false;
        try {
            if (!valid(plain)) {
                android.util.Log.w("GameGenSecret", "save rejected invalid key");
                return false;
            }
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, key(true));
            byte[] iv = cipher.getIV();
            if (iv == null || iv.length != IV_SIZE) throw new IOException("invalid nonce");
            cipher.updateAAD(MAGIC);
            encrypted = cipher.doFinal(plain);
            temporary = Files.createTempFile(root.toPath(), ".gg-secret-", ".tmp");
            try (FileOutputStream out = new FileOutputStream(temporary.toFile())) {
                out.write(MAGIC);
                out.write(iv);
                out.write(encrypted);
                out.getFD().sync();
            }
            // 只允许同目录原子替换；失败时保留原密文，不降级为非原子覆盖。
            Files.move(temporary, new File(root, STORED).toPath(),
                    StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            temporary = null;
            FileDescriptor directory = Os.open(root.getAbsolutePath(),
                    OsConstants.O_RDONLY | OsConstants.O_NOFOLLOW | OsConstants.O_CLOEXEC, 0);
            try {
                if (!OsConstants.S_ISDIR(Os.fstat(directory).st_mode)) throw new IOException("directory");
                Os.fsync(directory);
            } finally { Os.close(directory); }
            saved = true;
        } catch (Exception ex) {
            // 只记录异常类型，绝不记录凭据、异常消息或密钥材料。
            android.util.Log.w("GameGenSecret", "save failed type=" + ex.getClass().getSimpleName());
        } finally {
            if (plain != null) Arrays.fill(plain, (byte) 0);
            if (encrypted != null) Arrays.fill(encrypted, (byte) 0);
            if (temporary != null) {
                try { Files.deleteIfExists(temporary); } catch (Exception ignored) { }
            }
        }
        return saved;
    }

    public static synchronized byte[] load(Context context) {
        if (context == null) return null;
        File root = context.getNoBackupFilesDir();
        if (root == null) return null;
        byte[] record = null;
        byte[] plain = null;
        try {
            record = read(new File(root, STORED), MAX_RECORD);
            if (record.length < MAGIC.length + IV_SIZE + TAG_SIZE + 1) return null;
            for (int i = 0; i < MAGIC.length; i++) {
                if (record[i] != MAGIC[i]) return null;
            }
            SecretKey secret = key(false);
            if (secret == null) return null;
            byte[] iv = Arrays.copyOfRange(record, MAGIC.length, MAGIC.length + IV_SIZE);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, secret, new GCMParameterSpec(128, iv));
            cipher.updateAAD(MAGIC);
            int offset = MAGIC.length + IV_SIZE;
            plain = cipher.doFinal(record, offset, record.length - offset);
            if (!valid(plain)) return null;
            byte[] result = plain;
            plain = null;
            return result;
        } catch (Exception ignored) {
            return null;
        } finally {
            if (record != null) Arrays.fill(record, (byte) 0);
            if (plain != null) Arrays.fill(plain, (byte) 0);
        }
    }
}
