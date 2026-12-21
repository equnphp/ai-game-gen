import { Database } from "bun:sqlite"
import { drizzle } from "drizzle-orm/bun-sqlite"
import { createHash } from "node:crypto"
import { initialize, identity, createOffline, offlineStatus, verifyBoundSession, boundProject } from "./offline-store"
import { readLatestPage } from "./message-page-core"
import { inspectTurn, persistTurnResult, persistTurnStart, prepareTurnResult } from "./gamegen-turn"
import type { SessionID } from "./schema"

const maxImage = 8 * 1024 * 1024
export type Migration = Readonly<{ name: string; timestamp: number; sql: string; sha256: string }>
type JournalRow = { name: string; created_at: number; hash: string }

function sha256(bytes: string | Uint8Array) {
  return "sha256:" + createHash("sha256").update(bytes).digest("hex")
}

function checkMigrations(migrations: readonly Migration[]) {
  let previous = 0
  const names = new Set<string>()
  if (migrations.length === 0) throw new Error("OPENCODE_IPC_UNAVAILABLE")
  for (const row of migrations) {
    const match = /^(\d{4})(\d{2})(\d{2})(\d{2})(\d{2})(\d{2})_[a-z0-9_-]+$/.exec(row.name)
    if (!match || names.has(row.name) || row.timestamp <= previous
      || row.timestamp !== Date.UTC(+match[1], +match[2] - 1, +match[3], +match[4], +match[5], +match[6])
      || !row.sql.trim() || sha256(row.sql) !== row.sha256
    ) throw new Error("OPENCODE_IPC_UNAVAILABLE")
    names.add(row.name)
    previous = row.timestamp
  }
}

function checkJournal(client: Database, migrations: readonly Migration[]) {
  const rows = client.query<JournalRow, []>(
    "SELECT name, created_at, hash FROM __drizzle_migrations ORDER BY created_at, id",
  ).all()
  if (rows.length !== migrations.length || rows.some((row, index) =>
    row.name !== migrations[index].name || row.created_at !== migrations[index].timestamp
    || row.hash !== migrations[index].sha256
  )) throw new Error("OPENCODE_DB_IMAGE_INVALID")
}

function checkImage(bytes: Uint8Array) {
  if (bytes.length > maxImage) throw new Error("OPENCODE_IPC_LIMIT")
  if (
    bytes.length < 512 || !Buffer.from(bytes.subarray(0, 16)).equals(Buffer.from("SQLite format 3\0"))
    || bytes[18] !== 1 || bytes[19] !== 1
  ) throw new Error("OPENCODE_DB_IMAGE_INVALID")
}

function writeImage(client: Database) {
  if (client.inTransaction) throw new Error("OPENCODE_IPC_UNAVAILABLE")
  const bytes = client.serialize("main")
  checkImage(bytes)
  return bytes
}

function openImage(bytes: Uint8Array, readonly: boolean, migrations: readonly Migration[]) {
  checkImage(bytes)
  const client = Database.deserialize(bytes, { readonly })
  try {
    if (readonly) client.run("PRAGMA query_only=ON")
    else client.run("PRAGMA journal_mode=MEMORY")
    client.run("PRAGMA temp_store=MEMORY")
    client.run("PRAGMA foreign_keys=ON")
    checkJournal(client, migrations)
    return client
  } catch (error) {
    client.close()
    throw error
  }
}

/**
 * 隔离 worker 的固定内存库入口。SQL 迁移由同代已核 bundle 内嵌，外面只传被授权的 SQLite 映像。
 */
export function imageRuntime(input: readonly Migration[]) {
  const migrations = input.map((row) => ({ ...row }))
  checkMigrations(migrations)
  // 固定键顺序与 gg-json-v1 一致，SQL 摘要和长度均绑定生成时的实际迁移字节。
  const migrationsHash = sha256(JSON.stringify({
    entries: migrations.map((row, ordinal) => ({
      name: row.name,
      ordinal,
      sqlBytes: Buffer.byteLength(row.sql, "utf8"),
      sqlSha256: row.sha256,
      timestampMs: String(row.timestamp),
    })),
    format: "gg-android-opencode-pie-migrations/1",
  }))
  const migrationSteps = migrations.map((row) => ({
    sql: row.sql.split("--> statement-breakpoint"), folderMillis: row.timestamp,
    bps: true, name: row.name, hash: row.sha256,
  }))
  return {
    migrationsHash,
    initStore(rawBinding: unknown) {
      const client = new Database(":memory:")
      try {
        client.run("PRAGMA journal_mode=MEMORY")
        client.run("PRAGMA temp_store=MEMORY")
        client.run("PRAGMA foreign_keys=ON")
        const db = drizzle({ client })
        // 用已锁 Drizzle 同步 SQLite 迁移器，不经过自动查找迁移目录的包装入口。
        db.dialect.migrate(migrationSteps, db.session, undefined)
        checkJournal(client, migrations)
        db.transaction((tx) => initialize(tx, rawBinding), { behavior: "immediate" })
        return writeImage(client)
      } finally {
        client.close()
      }
    },
    createSession(bytes: Uint8Array, input: unknown) {
      const client = openImage(bytes, false, migrations)
      try {
        const db = drizzle({ client })
        const receipt = db.transaction((tx) => createOffline(tx, input), { behavior: "immediate" })
        return { receipt, image: receipt.outcome === "created" ? writeImage(client) : null }
      } finally {
        client.close()
      }
    },
    readSession(bytes: Uint8Array, rawBinding: unknown, id: SessionID, limit: number) {
      const binding = identity.parse(rawBinding)
      const client = openImage(bytes, true, migrations)
      try {
        const db = drizzle({ client })
        verifyBoundSession(db, binding, id)
        return readLatestPage(db, id, limit)
      } finally {
        client.close()
      }
    },
    getCreateStatus(bytes: Uint8Array, input: unknown) {
      const client = openImage(bytes, true, migrations)
      try {
        return offlineStatus(drizzle({ client }), input)
      } finally {
        client.close()
      }
    },
    persistTurnStart(bytes: Uint8Array, input: unknown, requestHash: string) {
      const client = openImage(bytes, false, migrations)
      try {
        const db = drizzle({ client })
        const result = db.transaction((tx) => persistTurnStart(tx, input, requestHash), { behavior: "immediate" })
        return { ...result, image: result.outcome === "written" ? writeImage(client) : null }
      } finally {
        client.close()
      }
    },
    async persistTurnResult(bytes: Uint8Array, input: unknown, suffix: Uint8Array, requestHash: string) {
      const client = openImage(bytes, false, migrations)
      try {
        const db = drizzle({ client })
        const prepared = await prepareTurnResult(db, input, suffix)
        const result = db.transaction((tx) => persistTurnResult(tx, prepared, requestHash), { behavior: "immediate" })
        return { ...result, image: result.outcome === "written" ? writeImage(client) : null }
      } finally {
        client.close()
      }
    },
    inspectTurn(bytes: Uint8Array, input: unknown) {
      const client = openImage(bytes, true, migrations)
      try {
        return inspectTurn(drizzle({ client }), input)
      } finally {
        client.close()
      }
    },
    verifyStore(bytes: Uint8Array, rawBinding: unknown, expectedMigrationsHash: string) {
      if (expectedMigrationsHash !== migrationsHash) throw new Error("OPENCODE_DB_IMAGE_INVALID")
      const binding = identity.parse(rawBinding)
      const client = openImage(bytes, true, migrations)
      try {
        boundProject(drizzle({ client }), binding)
        return { storeValid: true as const, migrationsHash }
      } finally {
        client.close()
      }
    },
  }
}
