import z from "zod"
import type { Database } from "../storage/db"
import { Identifier } from "../id/id"
import { Slug } from "../../../util/src/slug"
import { FileDiff } from "../snapshot/file-diff"
import { Ruleset } from "../permission/rules"
import type { ProjectID } from "../project/schema"
import type { WorkspaceID } from "../control-plane/schema"
import type { SessionID, MessageID, PartID } from "./schema"
import { SessionTable } from "./session.sql"

// 普通 Session 和受管 Android worker 使用同一会话定义和落库投影。
const parentTitlePrefix = "New session - "
const childTitlePrefix = "Child session - "

function createDefaultTitle(isChild = false) {
  return (isChild ? childTitlePrefix : parentTitlePrefix) + new Date().toISOString()
}

export function isDefaultTitle(title: string) {
  return new RegExp(
    `^(${parentTitlePrefix}|${childTitlePrefix})\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}\\.\\d{3}Z$`,
  ).test(title)
}

type SessionRow = typeof SessionTable.$inferSelect

export function fromRow(row: SessionRow): Info {
  const summary =
    row.summary_additions !== null || row.summary_deletions !== null || row.summary_files !== null
      ? {
          additions: row.summary_additions ?? 0,
          deletions: row.summary_deletions ?? 0,
          files: row.summary_files ?? 0,
          diffs: row.summary_diffs ?? undefined,
        }
      : undefined
  const share = row.share_url ? { url: row.share_url } : undefined
  const revert = row.revert ?? undefined
  return {
    id: row.id,
    slug: row.slug,
    projectID: row.project_id,
    workspaceID: row.workspace_id ?? undefined,
    directory: row.directory,
    parentID: row.parent_id ?? undefined,
    title: row.title,
    version: row.version,
    summary,
    share,
    revert,
    permission: row.permission ?? undefined,
    time: {
      created: row.time_created,
      updated: row.time_updated,
      compacting: row.time_compacting ?? undefined,
      archived: row.time_archived ?? undefined,
    },
  }
}

export function toRow(info: Info) {
  return {
    id: info.id,
    project_id: info.projectID,
    workspace_id: info.workspaceID,
    parent_id: info.parentID,
    slug: info.slug,
    directory: info.directory,
    title: info.title,
    version: info.version,
    share_url: info.share?.url,
    summary_additions: info.summary?.additions,
    summary_deletions: info.summary?.deletions,
    summary_files: info.summary?.files,
    summary_diffs: info.summary?.diffs,
    revert: info.revert ?? null,
    permission: info.permission,
    time_created: info.time.created,
    time_updated: info.time.updated,
    time_compacting: info.time.compacting,
    time_archived: info.time.archived,
  }
}

export const Info = z
  .object({
    id: Identifier.schema("session").pipe(z.custom<SessionID>()),
    slug: z.string(),
    projectID: z.string().pipe(z.custom<ProjectID>()),
    workspaceID: Identifier.schema("workspace").pipe(z.custom<WorkspaceID>()).optional(),
    directory: z.string(),
    parentID: Identifier.schema("session").pipe(z.custom<SessionID>()).optional(),
    summary: z
      .object({
        additions: z.number(),
        deletions: z.number(),
        files: z.number(),
        diffs: FileDiff.array().optional(),
      })
      .optional(),
    share: z
      .object({
        url: z.string(),
      })
      .optional(),
    title: z.string(),
    version: z.string(),
    time: z.object({
      created: z.number(),
      updated: z.number(),
      compacting: z.number().optional(),
      archived: z.number().optional(),
    }),
    permission: Ruleset.optional(),
    revert: z
      .object({
        messageID: Identifier.schema("message").pipe(z.custom<MessageID>()),
        partID: Identifier.schema("part").pipe(z.custom<PartID>()).optional(),
        snapshot: z.string().optional(),
        diff: z.string().optional(),
      })
      .optional(),
  })
  .meta({
    ref: "Session",
  })
export type Info = z.output<typeof Info>

// 私有 Android 原子创建与上游入口共用会话构造。调用方负责落库和发布。
export function draft(version: string, projectID: ProjectID, input: {
  id?: SessionID
  title?: string
  parentID?: SessionID
  workspaceID?: WorkspaceID
  directory: string
  permission?: Ruleset
}): Info {
  return {
    id: Identifier.descending("session", input.id) as SessionID,
    slug: Slug.create(),
    version: version,
    projectID,
    directory: input.directory,
    workspaceID: input.workspaceID,
    parentID: input.parentID,
    title: input.title ?? createDefaultTitle(!!input.parentID),
    permission: input.permission,
    time: {
      created: Date.now(),
      updated: Date.now(),
    },
  }
}

export const CreatedV1 = {
  type: "session.created",
  version: 1,
  aggregate: "sessionID",
  schema: z.object({
    sessionID: Identifier.schema("session").pipe(z.custom<SessionID>()),
    info: Info,
  }),
} as const

export function projectSessionCreated(db: Database.TxOrDb, data: z.output<typeof CreatedV1.schema>) {
  db.insert(SessionTable).values(toRow(data.info)).run()
}
