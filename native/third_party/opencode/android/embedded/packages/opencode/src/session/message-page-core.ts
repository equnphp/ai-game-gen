// 依赖图收敛约束：worker 只导入同一已锁 drizzle 归档内的最小叶子入口，根入口会连带 PostgreSQL 方言。
import { eq, inArray } from "drizzle-orm/sql/expressions/conditions"
import { desc } from "drizzle-orm/sql/expressions/select"
import type { MessageV2 } from "./message-v2"
import type { Database } from "../storage/db"
import type { SessionID } from "./schema"
import { SessionTable, MessageTable, PartTable } from "./session.sql"

export function messageInfo(row: typeof MessageTable.$inferSelect): MessageV2.Info {
  return { ...row.data, id: row.id, sessionID: row.session_id } as MessageV2.Info
}

export function messagePart(row: typeof PartTable.$inferSelect): MessageV2.Part {
  return {
    ...row.data, id: row.id, sessionID: row.session_id, messageID: row.message_id,
  } as MessageV2.Part
}

// 会话身份从 SQLite 列覆盖 JSON 数据。与上游分页和 Android 只读路径共用。
export function hydrateMessageRows(db: Database.TxOrDb, rows: (typeof MessageTable.$inferSelect)[]) {
  if (rows.length === 0) return []
  const partRows = db.select().from(PartTable)
    .where(inArray(PartTable.message_id, rows.map((row) => row.id)))
    .orderBy(PartTable.message_id, PartTable.id).all()
  const byMessage = new Map<string, MessageV2.Part[]>()
  for (const row of partRows) {
    const list = byMessage.get(row.message_id)
    if (list) list.push(messagePart(row))
    else byMessage.set(row.message_id, [messagePart(row)])
  }
  return rows.map((row) => ({ info: messageInfo(row), parts: byMessage.get(row.id) ?? [] }))
}

export function readLatestPage(db: Database.TxOrDb, sessionID: SessionID, limit: number) {
  if (!Number.isInteger(limit) || limit < 1 || limit > 256) throw new Error("OPENCODE_IPC_LIMIT")
  const exists = db.select({ id: SessionTable.id }).from(SessionTable).where(eq(SessionTable.id, sessionID)).get()
  if (!exists) throw new Error("OPENCODE_IPC_NOT_FOUND")
  const rows = db.select().from(MessageTable).where(eq(MessageTable.session_id, sessionID))
    .orderBy(desc(MessageTable.time_created), desc(MessageTable.id)).limit(limit).all()
  return hydrateMessageRows(db, rows).reverse()
}
