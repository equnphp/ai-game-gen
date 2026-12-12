package com.aimeta.gamegen.opencode.store.v1;

import android.os.ParcelFileDescriptor;

// 仅非空已提交代次返回管道读端。初始化空槽与一切失败均为 null。
parcelable OpenCodeCheckoutReply {
    byte[] envelope;
    @nullable ParcelFileDescriptor image;
}
