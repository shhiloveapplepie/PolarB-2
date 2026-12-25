package app.polarb.music;

import android.app.NativeActivity;
import android.os.Bundle;

/**
 * NativeActivity shell. The Rust library (libpolarb.so, loaded by the
 * framework through android.app.lib_name) drives the whole UI via
 * android-activity/winit and calls into NativeBridge for Android services.
 */
public class MainActivity extends NativeActivity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        NativeBridge.attachActivity(this);
    }

    @Override
    protected void onDestroy() {
        NativeBridge.detachActivity(this);
        super.onDestroy();
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        NativeBridge.onPermissionsResult(requestCode, permissions, grantResults);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, android.content.Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        NativeBridge.onActivityResult(requestCode, resultCode, data);
    }
}
