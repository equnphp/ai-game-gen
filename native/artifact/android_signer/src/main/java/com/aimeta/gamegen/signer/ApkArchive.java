package com.aimeta.gamegen.signer;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.util.Enumeration;
import java.util.HashSet;
import java.util.Set;
import java.util.zip.CRC32;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/** 使用独立 ZIP reader 检查玩家包的实物结构和实际成员。 */
final class ApkArchive {
    private ApkArchive() {}

    static void verify(Path apk) throws IOException {
        if (!Files.isRegularFile(apk, LinkOption.NOFOLLOW_LINKS) || Files.size(apk) > ApkSections.MAX_APK_BYTES) {
            throw new IOException("APK_ZIP_LAYOUT_INVALID");
        }
        Set<String> names = new HashSet<>();
        long expanded = 0;
        byte[] buffer = new byte[65536];
        try (ZipFile archive = new ZipFile(apk.toFile())) {
            Enumeration<? extends ZipEntry> entries = archive.entries();
            while (entries.hasMoreElements()) {
                ZipEntry entry = entries.nextElement();
                String name = entry.getName();
                if (names.size() >= 65535 || !names.add(name) || !allowed(name)
                        || entry.isDirectory() || entry.getMethod() != ZipEntry.STORED
                        || entry.getSize() < 0 || entry.getCompressedSize() != entry.getSize()
                        || entry.getSize() > ApkSections.MAX_APK_BYTES - expanded) {
                    throw new IOException("APK_ZIP_ENTRY_INVALID");
                }
                expanded += entry.getSize();
                verifyEntry(archive, entry, buffer);
            }
        }
        if (!names.contains("AndroidManifest.xml") || !names.contains("resources.arsc")
                || !names.contains("classes.dex") || !names.contains("assets/game/index.html")
                || !names.contains("assets/game/file-manifest.json")) {
            throw new IOException("APK_ZIP_MEMBER_MISSING");
        }
    }

    private static boolean allowed(String name) {
        if (name.equals("AndroidManifest.xml") || name.equals("resources.arsc") || name.equals("classes.dex")) return true;
        return (name.startsWith("assets/game/") || name.startsWith("assets/licenses/") || name.startsWith("res/"))
                && name.matches("[A-Za-z0-9_+.-]+(?:/[A-Za-z0-9_+.-]+)+")
                && !name.contains("/../") && !name.contains("/./")
                && !name.endsWith("/..") && !name.endsWith("/.");
    }

    private static void verifyEntry(ZipFile archive, ZipEntry entry, byte[] buffer) throws IOException {
        CRC32 crc = new CRC32();
        long bytes = 0;
        try (InputStream input = archive.getInputStream(entry)) {
            for (int size; (size = input.read(buffer)) != -1; ) {
                if (size == 0 || bytes > entry.getSize() - size) throw new IOException("APK_ZIP_ENTRY_INVALID");
                bytes += size;
                crc.update(buffer, 0, size);
            }
        }
        if (bytes != entry.getSize() || crc.getValue() != entry.getCrc()) {
            throw new IOException("APK_ZIP_ENTRY_INVALID");
        }
    }
}
