import { sqliteTable, text, integer } from "drizzle-orm/sqlite-core"
import { SessionTable, MessageTable } from "./session.sql"

// 每轮开始与完成标记和真实 OpenCode 消息同库，原号与模型调用号唯一。
export const GameGenTurnStart = sqliteTable("gg_turn_start", {
  turn_id: text().primaryKey(),
  start_request_id: text().notNull().unique(),
  plan_hash: text().notNull(),
  local_session_id: text().notNull(),
  upstream_session_id: text().notNull()
    .references(() => SessionTable.id, { onDelete: "restrict" }),
  user_message_id: text().notNull().unique()
    .references(() => MessageTable.id, { onDelete: "restrict" }),
  user_text: text().notNull(),
  model_call_id: text().notNull().unique(),
  input_hash: text().notNull(),
  grant_hash: text().notNull(),
  start_params_hash: text().notNull(),
  worker_request_hash: text().notNull(),
  created_at: integer().notNull(),
})

export const GameGenTurnResult = sqliteTable("gg_turn_result", {
  turn_id: text().primaryKey()
    .references(() => GameGenTurnStart.turn_id, { onDelete: "restrict" }),
  start_request_id: text().notNull(),
  plan_hash: text().notNull(),
  model_call_id: text().notNull(),
  input_hash: text().notNull(),
  assistant_message_id: text().notNull().unique()
    .references(() => MessageTable.id, { onDelete: "restrict" }),
  result_hash: text().notNull(),
  result_json: text().notNull(),
  worker_request_hash: text().notNull(),
  completed_at: integer().notNull(),
})
