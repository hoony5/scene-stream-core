package com.boiled.scenefixture;

import android.app.Activity;
import android.os.Bundle;
import android.widget.TextView;
import java.io.*;
import java.nio.charset.StandardCharsets;

public class MainActivity extends Activity {
    static { System.loadLibrary("scene_mobile_fixture"); }
    private native String runFixture(String dict,String model,String pcm);
    private File asset(String name) throws IOException {
        File dest=new File(getFilesDir(),name);
        try(InputStream input=getAssets().open(name); OutputStream output=new FileOutputStream(dest)){
            byte[] buf=new byte[65536]; int n;
            while((n=input.read(buf))!=-1)output.write(buf,0,n);
        }
        return dest;
    }
    @Override public void onCreate(Bundle state){
        super.onCreate(state);
        final TextView label=new TextView(this);label.setText("Scene fixture running");label.setPadding(24,60,24,24);
        label.setContentDescription("scene.fixture.status");setContentView(label);
        new Thread(new Runnable(){public void run(){
            String report;
            try{
                report=runFixture(asset("lexicon.db").getAbsolutePath(),asset("model.bin").getAbsolutePath(),asset("speech.f32").getAbsolutePath());
                if(report==null)report="{\"status\":\"fail\",\"reason\":\"JNI\"}";
            }catch(Exception e){report="{\"status\":\"fail\",\"reason\":\"fixture IO\"}";}
            final String value=report;
            try{
                File next=new File(getFilesDir(),"result.tmp");
                try(OutputStream out=new FileOutputStream(next)){out.write(value.getBytes(StandardCharsets.UTF_8));}
                if(!next.renameTo(new File(getFilesDir(),"result.json")))throw new IOException("rename");
            }catch(IOException e){runOnUiThread(new Runnable(){public void run(){label.setText("Scene fixture file-error");}});return;}
            runOnUiThread(new Runnable(){public void run(){label.setText(value.contains("\"status\":\"pass\"")?"Scene fixture passed":"Scene fixture failed");}});
        }},"scene-fixture").start();
    }
}
