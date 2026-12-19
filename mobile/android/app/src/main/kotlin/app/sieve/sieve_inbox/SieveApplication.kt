package app.sieve.sieve_inbox

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.os.Build
import com.google.firebase.FirebaseApp
import com.google.firebase.FirebaseOptions

/**
 * Sets up push before anything else runs, so a notification arriving while the app is closed finds Firebase
 * ready. Firebase's settings come from the Sieve server (GET /v1/push/config) and are kept here between starts;
 * the app has no google-services.json.
 */
class SieveApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        createChannel(this)
        savedOptions(this)?.let { initFirebase(this, it) }
    }

    companion object {
        const val CHANNEL_ID = "messages"
        private const val PREFS = "sieve_push"

        fun createChannel(context: Context) {
            if (Build.VERSION.SDK_INT < 26) return
            val channel = NotificationChannel(CHANNEL_ID, "Messages", NotificationManager.IMPORTANCE_HIGH).apply {
                description = "Messages and summaries that pass your notify settings"
            }
            context.getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
        }

        fun saveOptions(context: Context, o: Map<String, String>) {
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().apply {
                for ((k, v) in o) putString(k, v)
                apply()
            }
        }

        private fun savedOptions(context: Context): Map<String, String>? {
            val p = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val keys = listOf("apiKey", "appId", "projectId", "senderId")
            val values = keys.associateWith { p.getString(it, null) ?: return null }
            return values
        }

        /** Starts Firebase with these settings, unless it already runs (then the running settings stay). */
        fun initFirebase(context: Context, o: Map<String, String>): FirebaseApp {
            FirebaseApp.getApps(context).firstOrNull { it.name == FirebaseApp.DEFAULT_APP_NAME }?.let { return it }
            val options = FirebaseOptions.Builder()
                .setApiKey(o.getValue("apiKey"))
                .setApplicationId(o.getValue("appId"))
                .setProjectId(o.getValue("projectId"))
                .setGcmSenderId(o.getValue("senderId"))
                .build()
            return FirebaseApp.initializeApp(context, options)
        }
    }
}
