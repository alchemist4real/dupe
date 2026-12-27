package lol.dupe.app

import android.app.Notification
import android.content.ComponentName
import android.graphics.Bitmap
import android.graphics.Canvas
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import android.util.Base64
import java.io.ByteArrayOutputStream

/**
 * Hears every notification on the phone. The system keeps this service bound,
 * which also keeps the live connection to the PC up without a sticky one.
 */
class Ears : NotificationListenerService() {
  private val apps = HashMap<String, Pair<String, String>>()

  override fun onListenerConnected() {
    Core.boot(this)
    Core.ears = this
  }

  override fun onListenerDisconnected() {
    Core.ears = null
    requestRebind(ComponentName(this, Ears::class.java))
  }

  override fun onNotificationPosted(sbn: StatusBarNotification) {
    val n = sbn.notification
    // Music players, downloads, calls in progress and bundle headers aren't news.
    if (sbn.packageName == packageName || !sbn.isClearable) return
    if (n.flags and Notification.FLAG_GROUP_SUMMARY != 0) return
    if (n.category in NOISE) return
    val x = n.extras
    val title = x.getCharSequence(Notification.EXTRA_TITLE)?.toString().orEmpty()
    val body = (x.getCharSequence(Notification.EXTRA_BIG_TEXT) ?: x.getCharSequence(Notification.EXTRA_TEXT))?.toString().orEmpty()
    val (name, icon) = apps.getOrPut(sbn.packageName) { describe(sbn.packageName) }
    Core.boot(this)
    Core.posted(sbn.key, sbn.packageName, name, title, body, icon)
  }

  override fun onNotificationRemoved(sbn: StatusBarNotification) {
    if (sbn.packageName == packageName) return
    Core.boot(this)
    Core.removed(sbn.key)
  }

  private fun describe(pkg: String): Pair<String, String> = try {
    val info = packageManager.getApplicationInfo(pkg, 0)
    val bmp = Bitmap.createBitmap(72, 72, Bitmap.Config.ARGB_8888)
    packageManager.getApplicationIcon(info).apply {
      setBounds(0, 0, 72, 72)
      draw(Canvas(bmp))
    }
    val png = ByteArrayOutputStream().also { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }
    packageManager.getApplicationLabel(info).toString() to Base64.encodeToString(png.toByteArray(), Base64.NO_WRAP)
  } catch (e: Exception) {
    pkg to ""
  }

  private companion object {
    val NOISE = setOf(
      Notification.CATEGORY_TRANSPORT,
      Notification.CATEGORY_PROGRESS,
      Notification.CATEGORY_SERVICE,
    )
  }
}
