package lol.dupe.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import android.util.Base64
import android.util.Log

/** The Android half of the bridge in `src/android.rs`. */
@SuppressLint("StaticFieldLeak") // only ever the application context
object Core {
  private const val CHANNEL = "dupes"
  private lateinit var ctx: Context
  private var booted = false
  var activity: Activity? = null
  var ears: Ears? = null

  init {
    System.loadLibrary("dupe_app_lib")
  }

  @JvmStatic private external fun start(dir: String, name: String)
  @JvmStatic external fun posted(key: String, pkg: String, app: String, title: String, body: String, icon: String)
  @JvmStatic external fun removed(key: String)
  @JvmStatic external fun dismissed(id: String)
  @JvmStatic private external fun network()

  @Synchronized
  fun boot(from: Context) {
    if (booted) return
    booted = true
    ctx = from.applicationContext
    val channel = NotificationChannel(CHANNEL, "from your other devices", NotificationManager.IMPORTANCE_HIGH)
    manager().createNotificationChannel(channel)
    val name = Settings.Global.getString(ctx.contentResolver, "device_name") ?: Build.MODEL
    start(ctx.filesDir.path, name.lowercase())

    // The first callback is just the network we're already on.
    ctx.getSystemService(ConnectivityManager::class.java)
      .registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
        private var current: Network? = null
        override fun onAvailable(n: Network) {
          if (current != null && current != n) network()
          current = n
        }
      })
  }

  private fun manager() = ctx.getSystemService(NotificationManager::class.java)

  // ---- called from Rust, on its own threads ----

  @JvmStatic
  fun show(id: String, app: String, title: String, body: String, icon: String, code: String) {
    val immutable = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
    val uri = Uri.fromParts("dupe", id, null) // makes each PendingIntent distinct
    val open = PendingIntent.getActivity(ctx, 0, Intent(ctx, MainActivity::class.java), immutable)
    val swipe = PendingIntent.getBroadcast(ctx, 0, Intent(ctx, Swiped::class.java).setData(uri), immutable)
    val n = Notification.Builder(ctx, CHANNEL)
      .setSmallIcon(R.drawable.ic_stat)
      .setColor(ctx.getColor(R.color.hot))
      .setSubText(app)
      .setContentTitle(title.ifEmpty { app })
      .setContentText(body)
      .setStyle(Notification.BigTextStyle().bigText(body))
      .setContentIntent(open)
      .setDeleteIntent(swipe)
      .setAutoCancel(true)
    if (icon.isNotEmpty()) {
      val png = Base64.decode(icon, Base64.DEFAULT)
      BitmapFactory.decodeByteArray(png, 0, png.size)?.let { n.setLargeIcon(it) }
    }
    manager().notify(id, 1, n.build())
  }

  @JvmStatic
  fun hide(id: String) = manager().cancel(id, 1)

  @JvmStatic
  fun dismiss(key: String) {
    try {
      ears?.cancelNotification(key)
    } catch (e: SecurityException) {
      Log.w("dupe", "listener isn't connected", e)
    }
  }

  @JvmStatic
  fun perms(): Int {
    val listeners = Settings.Secure.getString(ctx.contentResolver, "enabled_notification_listeners") ?: ""
    val me = ComponentName(ctx, Ears::class.java)
    val listen = listeners.split(':').any { ComponentName.unflattenFromString(it) == me }
    val post = manager().areNotificationsEnabled()
    val battery = ctx.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(ctx.packageName)
    return (if (listen) 1 else 0) or (if (post) 2 else 0) or (if (battery) 4 else 0)
  }

  @SuppressLint("BatteryLife") // a live connection is the entire point of the app
  @JvmStatic
  fun ask(what: String) = Handler(Looper.getMainLooper()).post {
    val a = activity ?: return@post
    val pkg = Uri.fromParts("package", ctx.packageName, null)
    val canPrompt = Build.VERSION.SDK_INT >= 33 &&
      ctx.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED &&
      !asked
    if (what == "post" && canPrompt) {
      asked = true
      a.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 7)
      return@post
    }
    val intent = when (what) {
      "listen" -> Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)
      "battery" -> Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, pkg)
      "info" -> Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, pkg)
      else -> Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, ctx.packageName)
    }
    try {
      a.startActivity(intent)
    } catch (e: Exception) {
      a.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, pkg))
    }
  }.let {}

  private var asked = false
}

/** Someone swiped away a notification that came from another device. */
class Swiped : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    Core.boot(context)
    intent.data?.schemeSpecificPart?.let(Core::dismissed)
  }
}
