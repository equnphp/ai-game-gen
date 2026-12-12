package com.aimeta.gamegen.opencode.store.v1;

import android.os.IBinder;
import android.os.ParcelFileDescriptor;
import com.aimeta.gamegen.opencode.ipc.v1.IOpenCodeOfflineSession;
import com.aimeta.gamegen.opencode.store.v1.IOpenCodeImageStore;

// 唯一显式绑定的根接口。openSession 返回本连接独有的原五方法 Binder。
interface IOpenCodeStoreControl {
    IOpenCodeOfflineSession openSession(IBinder lifetime);
    byte[] attach(IOpenCodeOfflineSession session, in byte[] request, IOpenCodeImageStore store);
    byte[] prepareStore(in byte[] request);
    // 专用只读复验通道，禁止从这里回调宿主或排到正在等待 publish 的队列。
    byte[] verifyImage(in byte[] request, in ParcelFileDescriptor image);
    byte[] detach(in byte[] request);
}
