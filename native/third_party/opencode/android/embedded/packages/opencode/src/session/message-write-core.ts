import { MessageTable, PartTable } from "./session.sql"
import type { Database } from "../storage/db"

// 消息投影的唯一物理写入口；运行时 projector 和受管 turn 事务共用，避免分叉。
export function writeMessageRow(
  db: Database.TxOrDb,
  row: { id: string; sessionID: string; time_created: number; data: Record<string, unknown> },
) {
  return db.insert(MessageTable)
    .values({ id: row.id, session_id: row.sessionID, time_created: row.time_created, data: row.data as any })
    .onConflictDoUpdate({ target: MessageTable.id, set: { data: row.data as any } })
    .run()
}

export function insertMessageRow(
  db: Database.TxOrDb,
  row: { id: string; sessionID: string; time_created: number; data: Record<string, unknown> },
) {
  return db.insert(MessageTable)
    .values({ id: row.id, session_id: row.sessionID, time_created: row.time_created, data: row.data as any })
    .run()
}

export function insertPartRow(
  db: Database.TxOrDb,
  row: { id: string; messageID: string; sessionID: string; time_created: number; data: Record<string, unknown> },
) {
  return db.insert(PartTable)
    .values({
      id: row.id, message_id: row.messageID, session_id: row.sessionID,
      time_created: row.time_created, data: row.data as any,
    })
    .run()
}

export function writePartRow(
  db: Database.TxOrDb,
  row: { id: string; messageID: string; sessionID: string; time_created: number; data: Record<string, unknown> },
) {
  return db.insert(PartTable)
    .values({
      id: row.id, message_id: row.messageID, session_id: row.sessionID,
      time_created: row.time_created, data: row.data as any,
    })
    .onConflictDoUpdate({ target: PartTable.id, set: { data: row.data as any } })
    .run()
}
