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
    private Handler mCameraHandler;
    private CameraDevice mCameraDevice;
    private CameraCaptureSession mCaptureSession;
    private CaptureRequest.Builder mPreviewBuilder;
    private ImageReader mImageReader;
    private Size mPreviewSize;
    private String mCameraId;
    private int mSensorOrientation = 90;
    private boolean mHasFlash = false;
    private boolean mTorchOn = false;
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
        mCameraThread.quitSafely();
        try {
            mCameraThread.join(500);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        mCameraThread = null;
        mCameraHandler = null;
    }

    private void openCamera(int viewWidth, int viewHeight) {
        if (mCameraDevice != null || mFinished.get() || mCameraHandler == null) {
            return;
        }
        CameraManager manager = (CameraManager) getSystemService(Context.CAMERA_SERVICE);
        if (manager == null) {
            finishWithResult(STATUS_ERROR, "无法访问相机服务");
            return;
        }
        try {
            mCameraId = selectCameraId(manager);
            if (mCameraId == null) {
                finishWithResult(STATUS_ERROR, "当前设备没有可用的摄像头");
                return;
            }
            CameraCharacteristics chars = manager.getCameraCharacteristics(mCameraId);
            Integer orient = chars.get(CameraCharacteristics.SENSOR_ORIENTATION);
            mSensorOrientation = orient != null ? orient : 90;
            Boolean flash = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE);
            mHasFlash = Boolean.TRUE.equals(flash);
            runOnUiThread(() -> mTorchButton.setVisibility(mHasFlash ? View.VISIBLE : View.GONE));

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
            mPreviewSize = chooseTargetSize(previewSizes, 1280, 720);

            mImageReader = ImageReader.newInstance(
                    decodeSize.getWidth(), decodeSize.getHeight(), ImageFormat.YUV_420_888, 2);
            mImageReader.setOnImageAvailableListener(this::onImageAvailable, mCameraHandler);

            configureTransform(viewWidth, viewHeight);
            manager.openCamera(mCameraId, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice camera) {
                    synchronized (mCameraLock) {
                        if (mFinished.get()) {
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
                        camera.close();
                        if (mCameraDevice == camera) {
                            mCameraDevice = null;
                        }
                    }
                }

                @Override
                public void onError(CameraDevice camera, int error) {
                    synchronized (mCameraLock) {
                        camera.close();
                        if (mCameraDevice == camera) {
                            mCameraDevice = null;
                        }
                    }
                    finishWithResult(STATUS_ERROR, "打开相机失败（错误码 " + error + "）");
                }
            }, mCameraHandler);
        } catch (SecurityException e) {
            showPermissionDeniedPanel();
        } catch (CameraAccessException e) {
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
        synchronized (mCameraLock) {
            camera = mCameraDevice;
            reader = mImageReader;
        }
        if (camera == null || reader == null || !mTextureView.isAvailable()) {
            return;
        }
        SurfaceTexture texture = mTextureView.getSurfaceTexture();
        if (texture == null || mPreviewSize == null) {
            return;
        }
        texture.setDefaultBufferSize(mPreviewSize.getWidth(), mPreviewSize.getHeight());
        Surface previewSurface = new Surface(texture);
        Surface readerSurface = reader.getSurface();
        try {
            mPreviewBuilder = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            mPreviewBuilder.addTarget(previewSurface);
            mPreviewBuilder.addTarget(readerSurface);
            mPreviewBuilder.set(CaptureRequest.CONTROL_AF_MODE,
                    CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            mPreviewBuilder.set(CaptureRequest.CONTROL_AE_MODE,
                    CaptureRequest.CONTROL_AE_MODE_ON);

            camera.createCaptureSession(
                    Arrays.asList(previewSurface, readerSurface),
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession session) {
                            synchronized (mCameraLock) {
                                if (mCameraDevice != camera || mFinished.get()) {
                                    session.close();
                                    return;
                                }
                                mCaptureSession = session;
                            }
                            try {
                                session.setRepeatingRequest(mPreviewBuilder.build(), null, mCameraHandler);
                            } catch (CameraAccessException e) {
                                Log.w(TAG, "启动相机预览失败", e);
                                finishWithResult(STATUS_ERROR, "启动相机预览失败");
                            }
                        }

                        @Override
                        public void onConfigureFailed(CameraCaptureSession session) {
                            finishWithResult(STATUS_ERROR, "配置相机会话失败");
                        }
                    },
                    mCameraHandler);
        } catch (CameraAccessException e) {
            finishWithResult(STATUS_ERROR, "创建相机预览失败");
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
                Image.Plane plane = image.getPlanes()[0];
                ByteBuffer buffer = plane.getBuffer();
                int rowStride = plane.getRowStride();
                int pixelStride = plane.getPixelStride();
                int needed = width * height;
                if (mYBuffer == null || mYBuffer.length != needed) {
                    mYBuffer = new byte[needed];
                }
                if (pixelStride == 1 && rowStride == width) {
                    buffer.get(mYBuffer, 0, needed);
                } else {
                    for (int row = 0; row < height; row++) {
                        int rowStart = row * rowStride;
                        if (pixelStride == 1) {
                            buffer.position(rowStart);
                            buffer.get(mYBuffer, row * width, width);
                        } else {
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
        synchronized (mCameraLock) {
            session = mCaptureSession;
        }
        if (!mHasFlash || mPreviewBuilder == null || session == null || mCameraHandler == null) {
            return;
        }
        mTorchOn = !mTorchOn;
        try {
            mPreviewBuilder.set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON);
            mPreviewBuilder.set(CaptureRequest.FLASH_MODE,
                    mTorchOn ? CaptureRequest.FLASH_MODE_TORCH : CaptureRequest.FLASH_MODE_OFF);
            session.setRepeatingRequest(mPreviewBuilder.build(), null, mCameraHandler);
            mTorchButton.setText(mTorchOn ? "关灯" : "手电筒");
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
        if (mPreviewSize == null || viewWidth <= 0 || viewHeight <= 0) {
            return;
        }
        runOnUiThread(() -> {
            int rotation = displayRotation();
            Matrix matrix = new Matrix();
            RectF viewRect = new RectF(0, 0, viewWidth, viewHeight);
            float centerX = viewRect.centerX();
            float centerY = viewRect.centerY();
            int bufW = mPreviewSize.getWidth();
            int bufH = mPreviewSize.getHeight();

            if (rotation == Surface.ROTATION_90 || rotation == Surface.ROTATION_270) {
                RectF bufferRect = new RectF(0, 0, bufH, bufW);
                bufferRect.offset(centerX - bufferRect.centerX(), centerY - bufferRect.centerY());
                matrix.setRectToRect(viewRect, bufferRect, Matrix.ScaleToFit.FILL);
                float scale = Math.max((float) viewHeight / bufH, (float) viewWidth / bufW);
                matrix.postScale(scale, scale, centerX, centerY);
                matrix.postRotate(90 * (rotation - 2), centerX, centerY);
            } else {
                boolean swapped = (mSensorOrientation == 90 || mSensorOrientation == 270);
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
            if (mImageReader != null) {
                try {
                    mImageReader.close();
                } catch (Exception ignored) {
                }
                mImageReader = null;
            }
        }
        mTorchOn = false;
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
