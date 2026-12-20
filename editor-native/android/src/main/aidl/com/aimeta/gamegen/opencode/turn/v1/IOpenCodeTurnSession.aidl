package com.aimeta.gamegen.opencode.turn.v1;

import com.aimeta.gamegen.opencode.turn.v1.IOpenCodeModelBroker;

// 调用前须完成相同受管 Service 的离线握手。每条方法分别校验对应的 JSON 形状。
interface IOpenCodeTurnSession {
    byte[] startTurn(in byte[] request, IOpenCodeModelBroker broker);
    byte[] readTurn(in byte[] request);
    byte[] stopTurn(in byte[] request);
}
