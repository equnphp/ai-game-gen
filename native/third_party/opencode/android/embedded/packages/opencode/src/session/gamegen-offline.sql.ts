import { integer, sqliteTable, text } from "drizzle-orm/sqlite-core"
import type { SessionID } from "./schema"
import { SessionTable } from "./session.sql"

// 稳定身份由该库唯一的槽记录持有，创建收据不记录短期 nonce/epoch。
export const GameGenOfflineStore = sqliteTable("gg_offline_store", {
  singleton: integer().primaryKey(),
  binding: text().notNull(),
})

export const GameGenOfflineCreate = sqliteTable("gg_offline_create", {
  request_id: text().primaryKey(),
  local_session_id: text().notNull().unique(),
  upstream_session_id: text()
    .$type<SessionID>()
    .notNull()
    .unique()
    .references(() => SessionTable.id, { onDelete: "restrict" }),
  request_sha256: text().notNull(),
})
