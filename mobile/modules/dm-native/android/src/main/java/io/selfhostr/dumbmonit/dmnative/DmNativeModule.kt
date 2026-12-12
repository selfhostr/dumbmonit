package io.selfhostr.dumbmonit.dmnative

import android.Manifest
import android.content.Context
import android.os.Build
import com.google.firebase.messaging.FirebaseMessaging
import expo.modules.interfaces.permissions.PermissionsStatus
import expo.modules.kotlin.Promise
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.records.Field
import expo.modules.kotlin.records.Record
import java.util.concurrent.Executors

class FetchInit : Record {
  @Field val method: String? = null
  @Field val headers: Map<String, String>? = null
  @Field val body: String? = null
  @Field val timeoutMs: Double? = null
}

class DmNativeModule : Module() {
  private val io = Executors.newCachedThreadPool()

  /** Launch tap not yet handed to JS. */
  @Volatile private var initial: Map<String, Any>? = null

  private val context: Context
    get() = appContext.reactContext?.applicationContext ?: throw IllegalStateException("No React context")

  override fun definition() = ModuleDefinition {
    Name("DmNative")

    Events("onNotificationOpen", "onNotificationAction")

    OnCreate {
      NotificationBridge.module = this@DmNativeModule
      appContext.reactContext?.let { Notifier.ensureChannel(it) }
    }

    OnDestroy {
      if (NotificationBridge.module === this@DmNativeModule) NotificationBridge.module = null
      io.shutdown()
    }

    OnStartObserving("onNotificationOpen") { NotificationBridge.openObserved = true }
    OnStopObserving("onNotificationOpen") { NotificationBridge.openObserved = false }
    OnStartObserving("onNotificationAction") { NotificationBridge.actionObserved = true }
    OnStopObserving("onNotificationAction") { NotificationBridge.actionObserved = false }

    // Tap on a notification while the activity exists.
    OnNewIntent { intent ->
      val data = Notifier.openData(intent) ?: return@OnNewIntent
      Notifier.consume(intent)
      if (NotificationBridge.openObserved) sendEvent("onNotificationOpen", data) else initial = data
    }

    AsyncFunction("pinnedFetch") { url: String, options: FetchInit, pin: String?, promise: Promise ->
      val request = PinnedRequest(
        url = url,
        method = options.method ?: "GET",
        headers = options.headers ?: emptyMap(),
        body = options.body,
        timeoutMs = (options.timeoutMs ?: 15_000.0).toInt().coerceAtLeast(1_000),
        pin = pin,
      )
      io.execute {
        try {
          promise.resolve(PinnedHttp.execute(request).toMap())
        } catch (failure: PinnedFailure) {
          promise.reject(failure.code, failure.message, null)
        } catch (error: Exception) {
          promise.reject("NETWORK", error.message, error)
        }
      }
    }

    AsyncFunction("secureSet") { key: String, value: String, promise: Promise ->
      io.execute {
        try {
          SecureStore.set(context, key, value)
          promise.resolve(null)
        } catch (error: Exception) {
          promise.reject("SECURE_STORE", "Keystore write failed", error)
        }
      }
    }

    AsyncFunction("secureGet") { key: String, promise: Promise ->
      io.execute {
        try {
          promise.resolve(SecureStore.get(context, key))
        } catch (error: Exception) {
          promise.reject("SECURE_STORE", "Keystore read failed", error)
        }
      }
    }

    AsyncFunction("secureDelete") { key: String, promise: Promise ->
      try {
        SecureStore.delete(context, key)
        promise.resolve(null)
      } catch (error: Exception) {
        promise.reject("SECURE_STORE", "Keystore delete failed", error)
      }
    }

    AsyncFunction("registerPush") { promise: Promise ->
      withNotificationPermission(promise) {
        io.execute {
          val keys = try {
            PushKeys.loadOrCreate(context)
          } catch (error: Exception) {
            promise.reject("REGISTRATION_FAILED", "Could not store the push keys", error)
            return@execute
          }
          val messaging = try {
            FirebaseMessaging.getInstance()
          } catch (error: Exception) {
            promise.reject("REGISTRATION_FAILED", "Firebase is not configured (google-services.json)", error)
            return@execute
          }
          messaging.token.addOnCompleteListener { task ->
            val token = if (task.isSuccessful) task.result else null
            if (token.isNullOrEmpty()) {
              promise.reject("REGISTRATION_FAILED", task.exception?.message ?: "No FCM token", task.exception)
            } else {
              PushKeys.saveToken(context, token)
              promise.resolve(
                mapOf(
                  "platform" to "android",
                  "deviceToken" to token,
                  "p256dh" to B64.encodeUrl(keys.publicKey),
                  "auth" to B64.encodeUrl(keys.auth),
                ),
              )
            }
          }
        }
      }
    }

    AsyncFunction("unregisterPush") { promise: Promise ->
      io.execute {
        try {
          FirebaseMessaging.getInstance().deleteToken()
        } catch (_: Exception) {
          // Firebase absent: nothing registered.
        }
        PushKeys.delete(context)
        promise.resolve(null)
      }
    }

    AsyncFunction("getInitialNotification") { promise: Promise ->
      val pending = initial
      if (pending != null) {
        initial = null
        promise.resolve(pending)
        return@AsyncFunction
      }
      val intent = appContext.currentActivity?.intent
      val data = Notifier.openData(intent)
      Notifier.consume(intent)
      promise.resolve(data)
    }

    AsyncFunction("updateWidgetSnapshot") { json: String, promise: Promise ->
      io.execute {
        if (WidgetProvider.save(context, json)) {
          promise.resolve(null)
        } else {
          promise.reject("INVALID_SNAPSHOT", "The widget snapshot is not valid JSON of the expected shape", null)
        }
      }
    }
  }

  /** POST_NOTIFICATIONS on Android 13+, nothing to ask before. */
  private fun withNotificationPermission(promise: Promise, granted: () -> Unit) {
    if (Build.VERSION.SDK_INT < 33) {
      granted()
      return
    }
    val permissions = appContext.permissions
    if (permissions == null) {
      promise.reject("REGISTRATION_FAILED", "Permissions module unavailable", null)
      return
    }
    if (permissions.hasGrantedPermissions(Manifest.permission.POST_NOTIFICATIONS)) {
      granted()
      return
    }
    permissions.askForPermissions(
      { result ->
        if (result[Manifest.permission.POST_NOTIFICATIONS]?.status == PermissionsStatus.GRANTED) {
          granted()
        } else {
          promise.reject("PERMISSION_DENIED", "Notifications are not allowed", null)
        }
      },
      Manifest.permission.POST_NOTIFICATIONS,
    )
  }
}
