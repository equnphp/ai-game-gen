import z from "zod"

// 作者快照和受管会话共享同一个纯字段 Schema。
export const FileDiff = z
  .object({
    file: z.string(),
    before: z.string(),
    after: z.string(),
    additions: z.number(),
    deletions: z.number(),
    status: z.enum(["added", "deleted", "modified"]).optional(),
  })
  .meta({
    ref: "FileDiff",
  })
export type FileDiff = z.infer<typeof FileDiff>
