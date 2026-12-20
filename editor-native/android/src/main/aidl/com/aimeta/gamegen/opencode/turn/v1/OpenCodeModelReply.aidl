package com.aimeta.gamegen.opencode.turn.v1;

import android.os.ParcelFileDescriptor;

// 只有已完成回读的 pipe 形态携带一个只读管道端。
parcelable OpenCodeModelReply {
    byte[] envelope;
    @nullable ParcelFileDescriptor responseBody;
}
