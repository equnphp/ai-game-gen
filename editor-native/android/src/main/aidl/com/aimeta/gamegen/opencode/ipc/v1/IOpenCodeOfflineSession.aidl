package com.aimeta.gamegen.opencode.ipc.v1;

import com.aimeta.gamegen.opencode.ipc.v1.OpenCodeReadReply;

// 两种 Android 部署共用同一份定义。参数与回执按本包 README 的 UTF-8 JSON 合同校验。
interface IOpenCodeOfflineSession {
    byte[] handshake(in byte[] request);
    byte[] health(in byte[] request);
    byte[] createSession(in byte[] request);
    OpenCodeReadReply readSession(in byte[] request);
    // 只对账原创建请求。查询本身不创建会话。
    byte[] getCreateStatus(in byte[] request);
}
