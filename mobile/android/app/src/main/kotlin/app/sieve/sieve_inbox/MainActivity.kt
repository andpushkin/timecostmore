package app.sieve.sieve_inbox

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import com.google.firebase.messaging.FirebaseMessaging
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

/** The Flutter app plus the "sieve/push" channel: ask to notify, get this phone's push token, drop it. */
class MainActivity : FlutterActivity() {
    private var permissionResult: MethodChannel.Result? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "sieve/push").setMethodCallHandler { call, result ->
            when (call.method) {
                "allowed" -> result.success(allowed())
                "askPermission" -> askPermission(result)
                "token" -> {
                    val o = listOf("apiKey", "appId", "projectId", "senderId").associateWith { call.argument<String>(it) ?: "" }
                    if (o.values.any { it.isEmpty() }) {
                        result.error("config", "incomplete Firebase settings", null)
                        return@setMethodCallHandler
                    }
                    try {
                        SieveApplication.saveOptions(this, o)
                        SieveApplication.initFirebase(this, o)
                        FirebaseMessaging.getInstance().token.addOnCompleteListener { t ->
                            if (t.isSuccessful) result.success(t.result) else result.error("token", t.exception?.message ?: "no token", null)
                        }
                    } catch (e: Exception) {
                        result.error("firebase", e.message ?: e.toString(), null)
                    }
                }
                "deleteToken" -> try {
                    FirebaseMessaging.getInstance().deleteToken().addOnCompleteListener { result.success(null) }
                } catch (e: Exception) {
                    result.success(null) // Firebase never started: no token to drop
                }
                else -> result.notImplemented()
            }
        }
    }

    private fun allowed(): Boolean =
        Build.VERSION.SDK_INT < 33 || checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun askPermission(result: MethodChannel.Result) {
        if (allowed()) {
            result.success(true)
            return
        }
        permissionResult?.success(false)
        permissionResult = result
        requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), PERMISSION_REQUEST)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == PERMISSION_REQUEST) {
            permissionResult?.success(grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED)
            permissionResult = null
        }
    }

    private companion object {
        const val PERMISSION_REQUEST = 7301
    }
}
