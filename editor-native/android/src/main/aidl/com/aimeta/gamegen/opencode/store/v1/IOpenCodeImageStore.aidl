package com.aimeta.gamegen.opencode.store.v1;

import android.os.ParcelFileDescriptor;
import com.aimeta.gamegen.opencode.store.v1.OpenCodeCheckoutReply;

// 每次连接由可信宿主单独创建。confirm 只验证当代回调来源，不能读库。
interface IOpenCodeImageStore {
    byte[] confirm(in byte[] request);
    OpenCodeCheckoutReply checkout(in byte[] request);
    byte[] publish(in byte[] request, in ParcelFileDescriptor candidate);
    byte[] release(in byte[] request);
}
