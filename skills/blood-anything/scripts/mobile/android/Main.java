package org.bloodanything.preview;
import android.app.Activity;
import android.os.Bundle;
import android.webkit.*;
public final class Main extends Activity {
    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        WebView view = new WebView(this);
        setContentView(view);
        view.getSettings().setJavaScriptEnabled(true);
        view.getSettings().setAllowFileAccess(false);
        view.getSettings().setAllowContentAccess(false);
        view.getSettings().setBlockNetworkLoads(true);
        view.setWebViewClient(new WebViewClient(){
            public boolean shouldOverrideUrlLoading(WebView w, WebResourceRequest request) { return true; }
        });
        view.setWebChromeClient(new WebChromeClient(){
            @Override public void onReceivedTitle(WebView w, String title) {
                if ("BA_PASS".equals(title)) android.util.Log.i("BloodPreview", "BA_PASS");
            }
        });
        view.loadUrl("file:///android_asset/index.html");
    }
}
