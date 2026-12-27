package com.asketisch.zhuyemobile;

import android.Manifest;
import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.PorterDuff;
import android.graphics.PorterDuffXfermode;
import android.graphics.RectF;
import android.graphics.SurfaceTexture;
import android.graphics.drawable.GradientDrawable;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.provider.Settings;
import android.util.Log;
import android.util.Size;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

import com.google.zxing.BarcodeFormat;
import com.google.zxing.BinaryBitmap;
import com.google.zxing.DecodeHintType;
import com.google.zxing.LuminanceSource;
import com.google.zxing.MultiFormatReader;
import com.google.zxing.NotFoundException;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.Result;
import com.google.zxing.common.HybridBinarizer;

import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.Collections;
import java.util.EnumMap;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * 原生 QR 码扫描页：Camera2 + ZXing Core（纯 Java 离线解码，不依赖 Google Play Services）。
 *
 * <p>作为独立 Activity 运行，不修改 gpui-mobile 的 GpuiActivity，权限回调直接在本页处理。
 */
public class QrScannerActivity extends Activity {

    private static final String TAG = "zhuye-qr";
    private static final int REQ_CAMERA = 9401;
    private static final int STATUS_OK = 0;
    private static final int STATUS_CANCELLED = 1;
    private static final int STATUS_ERROR = 2;

    private final AtomicBoolean mFinished = new AtomicBoolean(false);
    private final AtomicBoolean mDecoding = new AtomicBoolean(false);
    private final Object mCameraLock = new Object();
    private final MultiFormatReader mReader = new MultiFormatReader();

    private TextureView mTextureView;
    private Button mTorchButton;
    private View mPermissionPanel;
    private FrameLayout mRoot;

    private HandlerThread mCameraThread;
    private volatile Handler mCameraHandler;
    private CameraDevice mCameraDevice;
    private CameraCaptureSession mCaptureSession;
    private CaptureRequest.Builder mPreviewBuilder;
    private Surface mPreviewSurface;
    private ImageReader mImageReader;
    private volatile Size mPreviewSize;
    private String mCameraId;
    private volatile int mSensorOrientation = 90;
    private boolean mHasFlash = false;
    private boolean mTorchOn = false;
    private boolean mCameraOpening = false;
    private boolean mRequestedPermission = false;
    private int mFrameCount = 0;
    private byte[] mYBuffer;

    /** 由 Rust JNI 调用，拉起扫码页面。 */
    public static void launch(Activity activity) {
        if (activity == null) {
            return;
        }
        Intent intent = new Intent(activity, QrScannerActivity.class);
        activity.startActivity(intent);
    }

    /** Rust JNI 回调：status 为 0=成功、1=取消、2=失败。 */
    private static native void nativeOnQrResult(int status, String text);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        Map<DecodeHintType, Object> hints = new EnumMap<>(DecodeHintType.class);
        hints.put(DecodeHintType.POSSIBLE_FORMATS, Collections.singletonList(BarcodeFormat.QR_CODE));
        hints.put(DecodeHintType.TRY_HARDER, Boolean.TRUE);
        mReader.setHints(hints);

        buildUi();
        if (hasCameraPermission()) {
            ensureCameraReady();
        } else {
            mRequestedPermission = true;
            requestPermissions(new String[]{Manifest.permission.CAMERA}, REQ_CAMERA);
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (mFinished.get()) {
            return;
        }
        if (hasCameraPermission()) {
            if (mPermissionPanel != null) {
                mPermissionPanel.setVisibility(View.GONE);
            }
            startBackgroundThread();
            if (mTextureView.isAvailable()) {
                openCamera(mTextureView.getWidth(), mTextureView.getHeight());
            }
        }
    }

    @Override
    protected void onPause() {
        closeCamera();
        stopBackgroundThread();
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        closeCamera();
        stopBackgroundThread();
        if (!isChangingConfigurations() && mFinished.compareAndSet(false, true)) {
            deliverResult(STATUS_CANCELLED, "");
        }
        super.onDestroy();
    }

    @Override
    public void onBackPressed() {
        finishWithResult(STATUS_CANCELLED, "");
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode != REQ_CAMERA) {
            return;
        }
        boolean granted = grantResults.length > 0 && grantResults[0] == PackageManager.PERMISSION_GRANTED;
        if (granted) {
            if (mPermissionPanel != null) {
                mPermissionPanel.setVisibility(View.GONE);
            }
            ensureCameraReady();
        } else {
            showPermissionDeniedPanel();
        }
    }

    private boolean hasCameraPermission() {
        return checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED;
    }

    private void ensureCameraReady() {
        startBackgroundThread();
        if (mTextureView.isAvailable()) {
            openCamera(mTextureView.getWidth(), mTextureView.getHeight());
        }
    }

    private void buildUi() {
        mRoot = new FrameLayout(this);
        mRoot.setBackgroundColor(Color.BLACK);

        mTextureView = new TextureView(this);
        mTextureView.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
            @Override
            public void onSurfaceTextureAvailable(SurfaceTexture surface, int width, int height) {
                if (hasCameraPermission()) {
                    openCamera(width, height);
                }
            }

            @Override
            public void onSurfaceTextureSizeChanged(SurfaceTexture surface, int width, int height) {
                configureTransform(width, height);
            }

            @Override
            public boolean onSurfaceTextureDestroyed(SurfaceTexture surface) {
                return true;
            }

            @Override
            public void onSurfaceTextureUpdated(SurfaceTexture surface) {
            }
        });
        mRoot.addView(mTextureView, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));

        View overlay = new OverlayView(this);
        mRoot.addView(overlay, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));

        int padH = dp(16);
        int padV = dp(8);
        int margin = dp(16);
        int topMargin = dp(28);

        Button cancelBtn = makePillButton("取消");
        cancelBtn.setPadding(padH, padV, padH, padV);
        cancelBtn.setOnClickListener(v -> finishWithResult(STATUS_CANCELLED, ""));
        FrameLayout.LayoutParams cancelLp = new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.TOP | Gravity.START);
        cancelLp.setMargins(margin, topMargin, 0, 0);
        mRoot.addView(cancelBtn, cancelLp);

        mTorchButton = makePillButton("手电筒");
        mTorchButton.setPadding(padH, padV, padH, padV);
        mTorchButton.setVisibility(View.GONE);
        mTorchButton.setOnClickListener(v -> toggleTorch());
        FrameLayout.LayoutParams torchLp = new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.TOP | Gravity.END);
        torchLp.setMargins(0, topMargin, margin, 0);
        mRoot.addView(mTorchButton, torchLp);

        TextView hint = new TextView(this);
        hint.setText("将桌面端二维码放入框内");
        hint.setTextColor(Color.WHITE);
        hint.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        hint.setGravity(Gravity.CENTER);
        FrameLayout.LayoutParams hintLp = new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        hintLp.setMargins(margin, 0, margin, dp(48));
        mRoot.addView(hint, hintLp);

        setContentView(mRoot);
    }

    private Button makePillButton(String text) {
        Button btn = new Button(this);
        btn.setAllCaps(false);
        btn.setText(text);
        btn.setTextColor(Color.WHITE);
        btn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(Color.argb(120, 0, 0, 0));
        bg.setCornerRadius(dp(18));
        btn.setBackground(bg);
        return btn;
    }

    private void showPermissionDeniedPanel() {
        if (mPermissionPanel != null) {
            mPermissionPanel.setVisibility(View.VISIBLE);
            return;
        }
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setGravity(Gravity.CENTER);
        panel.setBackgroundColor(Color.rgb(9, 9, 11));
        int pad = dp(24);
        panel.setPadding(pad, pad, pad, pad);

        TextView msg = new TextView(this);
        msg.setText("需要相机权限才能扫描桌面端二维码。");
        msg.setTextColor(Color.WHITE);
        msg.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        msg.setGravity(Gravity.CENTER);
        panel.addView(msg);

        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.HORIZONTAL);
        actions.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams actionsLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT);
        actionsLp.topMargin = dp(20);

        Button settingsBtn = makePillButton("打开设置");
        settingsBtn.setPadding(dp(18), dp(10), dp(18), dp(10));
        settingsBtn.setOnClickListener(v -> {
            Intent intent = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS);
            intent.setData(Uri.fromParts("package", getPackageName(), null));
            startActivity(intent);
        });
        actions.addView(settingsBtn);

        View spacer = new View(this);
        actions.addView(spacer, new LinearLayout.LayoutParams(dp(12), 1));

        Button backBtn = makePillButton("返回");
        backBtn.setPadding(dp(18), dp(10), dp(18), dp(10));
        backBtn.setOnClickListener(v -> finishWithResult(STATUS_ERROR, "需要相机权限才能扫码，请在系统设置中开启"));
        actions.addView(backBtn);

        panel.addView(actions, actionsLp);
        mPermissionPanel = panel;
        mRoot.addView(panel, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));
        if (mRequestedPermission && !shouldShowRequestPermissionRationale(Manifest.permission.CAMERA)) {
            msg.setText("相机权限已被拒绝，请前往系统设置开启后再扫码。");
        }
    }

    private void startBackgroundThread() {
        if (mCameraThread != null) {
            return;
        }
        mCameraThread = new HandlerThread("zhuye-qr-camera");
        mCameraThread.start();
        mCameraHandler = new Handler(mCameraThread.getLooper());
    }

    private void stopBackgroundThread() {
        if (mCameraThread == null) {
            return;
        }
        synchronized (mCameraLock) {
            mCameraHandler = null;
        }
        mCameraThread.quitSafely();
        try {
            mCameraThread.join(500);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        mCameraThread = null;
    }

    private void openCamera(int viewWidth, int viewHeight) {
        Handler handler;
        synchronized (mCameraLock) {
            if (mCameraDevice != null || mCameraOpening || mFinished.get() || mCameraHandler == null) {
                return;
            }
            handler = mCameraHandler;
            mCameraOpening = true;
        }
        CameraManager manager = (CameraManager) getSystemService(Context.CAMERA_SERVICE);
        if (manager == null) {
            synchronized (mCameraLock) {
                mCameraOpening = false;
            }
            finishWithResult(STATUS_ERROR, "无法访问相机服务");
            return;
        }
        if (!handler.post(() -> openCameraOnHandler(manager, handler, viewWidth, viewHeight))) {
            synchronized (mCameraLock) {
                mCameraOpening = false;
            }
        }
    }

    private void openCameraOnHandler(CameraManager manager, Handler handler, int viewWidth, int viewHeight) {
        synchronized (mCameraLock) {
            if (mCameraHandler != handler || mCameraDevice != null || mFinished.get()) {
                mCameraOpening = false;
                return;
            }
        }
        try {
            String cameraId = selectCameraId(manager);
            if (cameraId == null) {
                finishWithResult(STATUS_ERROR, "当前设备没有可用的摄像头");
                return;
            }
            CameraCharacteristics chars = manager.getCameraCharacteristics(cameraId);
            Integer orient = chars.get(CameraCharacteristics.SENSOR_ORIENTATION);
            int sensorOrientation = orient != null ? orient : 90;
            Boolean flash = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE);
            boolean hasFlash = Boolean.TRUE.equals(flash);

            StreamConfigurationMap map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
            if (map == null) {
                finishWithResult(STATUS_ERROR, "无法读取相机分辨率配置");
                return;
            }
            Size[] yuvSizes = map.getOutputSizes(ImageFormat.YUV_420_888);
            Size[] previewSizes = map.getOutputSizes(SurfaceTexture.class);
            if (yuvSizes == null || yuvSizes.length == 0 || previewSizes == null || previewSizes.length == 0) {
                finishWithResult(STATUS_ERROR, "当前设备不支持二维码扫描预览");
                return;
            }
            Size decodeSize = chooseTargetSize(yuvSizes, 1280, 720);
            Size previewSize = chooseTargetSize(previewSizes, 1280, 720);

            ImageReader reader = ImageReader.newInstance(
                    decodeSize.getWidth(), decodeSize.getHeight(), ImageFormat.YUV_420_888, 2);
            reader.setOnImageAvailableListener(this::onImageAvailable, handler);
            synchronized (mCameraLock) {
                if (mCameraHandler != handler || mFinished.get()) {
                    reader.close();
                    mCameraOpening = false;
                    return;
                }
                mCameraId = cameraId;
                mSensorOrientation = sensorOrientation;
                mHasFlash = hasFlash;
                mPreviewSize = previewSize;
                if (mImageReader != null) {
                    mImageReader.close();
                }
                mImageReader = reader;
            }
            runOnUiThread(() -> mTorchButton.setVisibility(hasFlash ? View.VISIBLE : View.GONE));
            configureTransform(viewWidth, viewHeight);
            manager.openCamera(cameraId, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice camera) {
                    synchronized (mCameraLock) {
                        mCameraOpening = false;
                        if (mFinished.get() || mCameraHandler != handler) {
                            camera.close();
                            return;
                        }
                        mCameraDevice = camera;
                    }
                    createPreviewSession();
                }

                @Override
                public void onDisconnected(CameraDevice camera) {
                    synchronized (mCameraLock) {
                        mCameraOpening = false;
                        camera.close();
                        if (mCameraDevice == camera) {
                            mCameraDevice = null;
                        }
                    }
                }

                @Override
                public void onError(CameraDevice camera, int error) {
                    synchronized (mCameraLock) {
                        mCameraOpening = false;
                        camera.close();
                        if (mCameraDevice == camera) {
                            mCameraDevice = null;
                        }
                    }
                    finishWithResult(STATUS_ERROR, "打开相机失败（错误码 " + error + "）");
                }
            }, handler);
        } catch (SecurityException e) {
            synchronized (mCameraLock) {
                mCameraOpening = false;
            }
            runOnUiThread(this::showPermissionDeniedPanel);
        } catch (CameraAccessException e) {
            synchronized (mCameraLock) {
                mCameraOpening = false;
            }
            finishWithResult(STATUS_ERROR, "打开相机失败：" + e.getMessage());
        }
    }

    private String selectCameraId(CameraManager manager) throws CameraAccessException {
        String fallback = null;
        for (String id : manager.getCameraIdList()) {
            CameraCharacteristics chars = manager.getCameraCharacteristics(id);
            Integer facing = chars.get(CameraCharacteristics.LENS_FACING);
            if (facing != null && facing == CameraCharacteristics.LENS_FACING_BACK) {
                return id;
            }
            if (fallback == null) {
                fallback = id;
            }
        }
        return fallback;
    }

    private Size chooseTargetSize(Size[] sizes, int targetW, int targetH) {
        Size best = sizes[0];
        int bestScore = Integer.MAX_VALUE;
        for (Size s : sizes) {
            int w = s.getWidth();
            int h = s.getHeight();
            int penalty = (w > 1920 || h > 1080) ? 10000 : 0;
            int score = penalty + Math.abs(w - targetW) + Math.abs(h - targetH);
            if (score < bestScore) {
                bestScore = score;
                best = s;
            }
        }
        return best;
    }

    private void createPreviewSession() {
        CameraDevice camera;
        ImageReader reader;
        Handler handler;
        synchronized (mCameraLock) {
            camera = mCameraDevice;
            reader = mImageReader;
            handler = mCameraHandler;
        }
        if (camera == null || reader == null || handler == null || !mTextureView.isAvailable()) {
            return;
        }
        SurfaceTexture texture = mTextureView.getSurfaceTexture();
        Size previewSize = mPreviewSize;
        if (texture == null || previewSize == null) {
            return;
        }
        texture.setDefaultBufferSize(previewSize.getWidth(), previewSize.getHeight());
        Surface previewSurface = new Surface(texture);
        Surface oldSurface;
        synchronized (mCameraLock) {
            if (mCameraDevice != camera || mCameraHandler != handler || mFinished.get()) {
                previewSurface.release();
                return;
            }
            oldSurface = mPreviewSurface;
            mPreviewSurface = previewSurface;
        }
        if (oldSurface != null) {
            try {
                oldSurface.release();
            } catch (Exception ignored) {
            }
        }
        Surface readerSurface = reader.getSurface();
        try {
            CaptureRequest.Builder builder = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            builder.addTarget(previewSurface);
            builder.addTarget(readerSurface);
            builder.set(CaptureRequest.CONTROL_AF_MODE,
                    CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            builder.set(CaptureRequest.CONTROL_AE_MODE,
                    CaptureRequest.CONTROL_AE_MODE_ON);
            synchronized (mCameraLock) {
                if (mCameraDevice != camera || mCameraHandler != handler || mFinished.get()) {
                    releasePreviewSurface(previewSurface);
                    return;
                }
                mPreviewBuilder = builder;
            }

            camera.createCaptureSession(
                    Arrays.asList(previewSurface, readerSurface),
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession session) {
                            CaptureRequest.Builder activeBuilder;
                            Handler activeHandler;
                            synchronized (mCameraLock) {
                                if (mCameraDevice != camera || mFinished.get() || mCameraHandler == null) {
                                    session.close();
                                    return;
                                }
                                mCaptureSession = session;
                                activeBuilder = mPreviewBuilder;
                                activeHandler = mCameraHandler;
                            }
                            if (activeBuilder == null || activeHandler == null) {
                                return;
                            }
                            try {
                                session.setRepeatingRequest(activeBuilder.build(), null, activeHandler);
                            } catch (CameraAccessException e) {
                                Log.w(TAG, "启动相机预览失败", e);
                                releasePreviewSurface(previewSurface);
                                finishWithResult(STATUS_ERROR, "启动相机预览失败");
                            }
                        }

                        @Override
                        public void onConfigureFailed(CameraCaptureSession session) {
                            releasePreviewSurface(previewSurface);
                            finishWithResult(STATUS_ERROR, "配置相机会话失败");
                        }
                    },
                    handler);
        } catch (CameraAccessException e) {
            releasePreviewSurface(previewSurface);
            finishWithResult(STATUS_ERROR, "创建相机预览失败");
        }
    }

    private void releasePreviewSurface(Surface surface) {
        if (surface == null) {
            return;
        }
        boolean owned;
        synchronized (mCameraLock) {
            owned = (mPreviewSurface == surface);
            if (owned) {
                mPreviewSurface = null;
            }
        }
        if (owned) {
            try {
                surface.release();
            } catch (Exception ignored) {
            }
        }
    }

    private void onImageAvailable(ImageReader reader) {
        Image image = null;
        try {
            image = reader.acquireLatestImage();
            if (image == null || mFinished.get() || !mDecoding.compareAndSet(false, true)) {
                return;
            }
            try {
                int width = image.getWidth();
                int height = image.getHeight();
                if (width <= 0 || height <= 0) {
                    return;
                }
                Image.Plane plane = image.getPlanes()[0];
                ByteBuffer buffer = plane.getBuffer();
                buffer.rewind();
                int rowStride = plane.getRowStride();
                int pixelStride = plane.getPixelStride();
                int needed = width * height;
                if (mYBuffer == null || mYBuffer.length != needed) {
                    mYBuffer = new byte[needed];
                }
                if (pixelStride == 1 && rowStride == width) {
                    if (buffer.remaining() < needed) {
                        Log.w(TAG, "Y 平面字节不足：remaining=" + buffer.remaining() + " needed=" + needed);
                        return;
                    }
                    buffer.get(mYBuffer, 0, needed);
                } else {
                    for (int row = 0; row < height; row++) {
                        int rowStart = row * rowStride;
                        if (pixelStride == 1) {
                            if (rowStart < 0 || rowStart + width > buffer.limit()) {
                                Log.w(TAG, "Y 平面行越界：row=" + row + " limit=" + buffer.limit());
                                return;
                            }
                            buffer.position(rowStart);
                            buffer.get(mYBuffer, row * width, width);
                        } else {
                            int lastIndex = rowStart + (width - 1) * pixelStride;
                            if (rowStart < 0 || lastIndex >= buffer.limit()) {
                                Log.w(TAG, "Y 平面像素越界：row=" + row + " limit=" + buffer.limit());
                                return;
                            }
                            for (int col = 0; col < width; col++) {
                                mYBuffer[row * width + col] = buffer.get(rowStart + col * pixelStride);
                            }
                        }
                    }
                }
                LuminanceSource source = new PlanarYUVLuminanceSource(
                        mYBuffer, width, height, 0, 0, width, height, false);
                // 奇偶帧交替尝试反色识别，兼容深色背景二维码屏幕。
                if ((mFrameCount++ & 1) == 1) {
                    source = source.invert();
                }
                BinaryBitmap bitmap = new BinaryBitmap(new HybridBinarizer(source));
                Result result = mReader.decodeWithState(bitmap);
                String text = result.getText();
                if (text != null && !text.isEmpty()) {
                    runOnUiThread(() -> finishWithResult(STATUS_OK, text));
                }
            } catch (NotFoundException ignored) {
                // 当前帧没有二维码，忽略等待下一帧。
            } catch (Exception e) {
                Log.w(TAG, "解码二维码异常", e);
            } finally {
                mReader.reset();
                mDecoding.set(false);
            }
        } finally {
            if (image != null) {
                image.close();
            }
        }
    }

    private void toggleTorch() {
        CameraCaptureSession session;
        CaptureRequest.Builder builder;
        Handler handler;
        boolean nextTorch;
        synchronized (mCameraLock) {
            session = mCaptureSession;
            builder = mPreviewBuilder;
            handler = mCameraHandler;
            if (!mHasFlash || builder == null || session == null || handler == null) {
                return;
            }
            nextTorch = !mTorchOn;
        }
        try {
            builder.set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON);
            builder.set(CaptureRequest.FLASH_MODE,
                    nextTorch ? CaptureRequest.FLASH_MODE_TORCH : CaptureRequest.FLASH_MODE_OFF);
            session.setRepeatingRequest(builder.build(), null, handler);
            synchronized (mCameraLock) {
                if (mCaptureSession == session) {
                    mTorchOn = nextTorch;
                }
            }
            mTorchButton.setText(nextTorch ? "关灯" : "手电筒");
        } catch (CameraAccessException e) {
            Log.w(TAG, "切换手电筒失败", e);
        }
    }

    @SuppressWarnings("deprecation")
    private int displayRotation() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && getDisplay() != null) {
            return getDisplay().getRotation();
        }
        return getWindowManager().getDefaultDisplay().getRotation();
    }

    private void configureTransform(int viewWidth, int viewHeight) {
        Size previewSize = mPreviewSize;
        if (previewSize == null || viewWidth <= 0 || viewHeight <= 0) {
            return;
        }
        runOnUiThread(() -> {
            int rotation = displayRotation();
            Matrix matrix = new Matrix();
            RectF viewRect = new RectF(0, 0, viewWidth, viewHeight);
            float centerX = viewRect.centerX();
            float centerY = viewRect.centerY();
            int bufW = previewSize.getWidth();
            int bufH = previewSize.getHeight();

            if (rotation == Surface.ROTATION_90 || rotation == Surface.ROTATION_270) {
                RectF bufferRect = new RectF(0, 0, bufH, bufW);
                bufferRect.offset(centerX - bufferRect.centerX(), centerY - bufferRect.centerY());
                matrix.setRectToRect(viewRect, bufferRect, Matrix.ScaleToFit.FILL);
                float scale = Math.max((float) viewHeight / bufH, (float) viewWidth / bufW);
                matrix.postScale(scale, scale, centerX, centerY);
                matrix.postRotate(90 * (rotation - 2), centerX, centerY);
            } else {
                int sensorOrientation = mSensorOrientation;
                boolean swapped = (sensorOrientation == 90 || sensorOrientation == 270);
                float naturalW = swapped ? bufH : bufW;
                float naturalH = swapped ? bufW : bufH;
                float scale = Math.max(viewWidth / naturalW, viewHeight / naturalH);
                float scaleX = (naturalW * scale) / viewWidth;
                float scaleY = (naturalH * scale) / viewHeight;
                matrix.postScale(scaleX, scaleY, centerX, centerY);
                if (rotation == Surface.ROTATION_180) {
                    matrix.postRotate(180, centerX, centerY);
                }
            }
            mTextureView.setTransform(matrix);
        });
    }

    private void closeCamera() {
        synchronized (mCameraLock) {
            mCameraOpening = false;
            mTorchOn = false;
            mPreviewBuilder = null;
            if (mCaptureSession != null) {
                try {
                    mCaptureSession.close();
                } catch (Exception ignored) {
                }
                mCaptureSession = null;
            }
            if (mCameraDevice != null) {
                try {
                    mCameraDevice.close();
                } catch (Exception ignored) {
                }
                mCameraDevice = null;
            }
            if (mPreviewSurface != null) {
                try {
                    mPreviewSurface.release();
                } catch (Exception ignored) {
                }
                mPreviewSurface = null;
            }
            if (mImageReader != null) {
                try {
                    mImageReader.close();
                } catch (Exception ignored) {
                }
                mImageReader = null;
            }
        }
    }

    private void finishWithResult(int status, String text) {
        if (!mFinished.compareAndSet(false, true)) {
            return;
        }
        closeCamera();
        deliverResult(status, text != null ? text : "");
        finish();
    }

    private void deliverResult(int status, String text) {
        try {
            nativeOnQrResult(status, text);
        } catch (UnsatisfiedLinkError e) {
            Log.e(TAG, "nativeOnQrResult 尚未注册", e);
        }
    }

    private int dp(int value) {
        return Math.round(TypedValue.applyDimension(
                TypedValue.COMPLEX_UNIT_DIP, value, getResources().getDisplayMetrics()));
    }

    /** 半透明遮罩 + 居中圆角取景框与四角标线。 */
    private static final class OverlayView extends View {
        private final Paint mMaskPaint = new Paint();
        private final Paint mClearPaint = new Paint();
        private final Paint mCornerPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF mRect = new RectF();

        OverlayView(Context context) {
            super(context);
            setLayerType(LAYER_TYPE_SOFTWARE, null);
            mMaskPaint.setColor(Color.argb(148, 0, 0, 0));
            mClearPaint.setXfermode(new PorterDuffXfermode(PorterDuff.Mode.CLEAR));
            mCornerPaint.setColor(Color.WHITE);
            mCornerPaint.setStyle(Paint.Style.STROKE);
            mCornerPaint.setStrokeCap(Paint.Cap.ROUND);
            mCornerPaint.setStrokeWidth(3f * getResources().getDisplayMetrics().density);
        }

        @Override
        protected void onDraw(Canvas canvas) {
            super.onDraw(canvas);
            int w = getWidth();
            int h = getHeight();
            float side = Math.min(w, h) * 0.66f;
            float left = (w - side) / 2f;
            float top = (h - side) / 2f - 16f * getResources().getDisplayMetrics().density;
            float radius = 12f * getResources().getDisplayMetrics().density;
            mRect.set(left, top, left + side, top + side);

            canvas.drawRect(0, 0, w, h, mMaskPaint);
            canvas.drawRoundRect(mRect, radius, radius, mClearPaint);

            float corner = 24f * getResources().getDisplayMetrics().density;
            // 左上
            canvas.drawLine(mRect.left, mRect.top + corner, mRect.left, mRect.top, mCornerPaint);
            canvas.drawLine(mRect.left, mRect.top, mRect.left + corner, mRect.top, mCornerPaint);
            // 右上
            canvas.drawLine(mRect.right - corner, mRect.top, mRect.right, mRect.top, mCornerPaint);
            canvas.drawLine(mRect.right, mRect.top, mRect.right, mRect.top + corner, mCornerPaint);
            // 右下
            canvas.drawLine(mRect.right, mRect.bottom - corner, mRect.right, mRect.bottom, mCornerPaint);
            canvas.drawLine(mRect.right, mRect.bottom, mRect.right - corner, mRect.bottom, mCornerPaint);
            // 左下
            canvas.drawLine(mRect.left + corner, mRect.bottom, mRect.left, mRect.bottom, mCornerPaint);
            canvas.drawLine(mRect.left, mRect.bottom, mRect.left, mRect.bottom - corner, mCornerPaint);
        }
    }
}
