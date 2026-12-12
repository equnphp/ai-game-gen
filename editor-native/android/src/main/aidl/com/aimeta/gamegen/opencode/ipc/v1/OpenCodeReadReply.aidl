package com.aimeta.gamegen.opencode.ipc.v1;

import android.os.ParcelFileDescriptor;

// 普通结果从 envelope 返回。大消息页用服务端创建的只读管道端返回。
parcelable OpenCodeReadReply {
    byte[] envelope;
    @nullable ParcelFileDescriptor messagePage;
}
