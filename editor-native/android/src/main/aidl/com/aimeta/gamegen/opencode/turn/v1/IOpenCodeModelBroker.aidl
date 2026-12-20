package com.aimeta.gamegen.opencode.turn.v1;

import com.aimeta.gamegen.opencode.turn.v1.OpenCodeModelReply;

// 仅供已核运行连接调用。提交接口登记一次外发，模型 I/O 由宿主异步完成。
interface IOpenCodeModelBroker {
    byte[] submitModel(in byte[] request);
    OpenCodeModelReply readModel(in byte[] request);
}
