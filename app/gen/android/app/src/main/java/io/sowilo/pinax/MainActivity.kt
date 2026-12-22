package io.sowilo.pinax

import android.graphics.Color
import android.os.Bundle
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // The reader has a light page only, whatever the phone's theme, so the icons over it are dark.
    val overLight = SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
    enableEdgeToEdge(overLight, overLight)
    super.onCreate(savedInstanceState)
  }
}
