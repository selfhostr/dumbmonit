import ExpoModulesCore
import WidgetKit

struct FetchInit: Record {
  @Field var method: String?
  @Field var headers: [String: String]?
  @Field var body: String?
  @Field var timeoutMs: Double?
}

public class DmNativeModule: Module {
  public func definition() -> ModuleDefinition {
    Name("DmNative")

    Events("onNotificationOpen", "onNotificationAction")

    OnCreate {
      DispatchQueue.main.async { NotificationRouter.shared.module = self }
    }

    OnStartObserving("onNotificationOpen") {
      DispatchQueue.main.async { NotificationRouter.shared.openObserved = true }
    }

    OnStopObserving("onNotificationOpen") {
      DispatchQueue.main.async { NotificationRouter.shared.openObserved = false }
    }

    OnStartObserving("onNotificationAction") {
      DispatchQueue.main.async { NotificationRouter.shared.actionObserved = true }
    }

    OnStopObserving("onNotificationAction") {
      DispatchQueue.main.async { NotificationRouter.shared.actionObserved = false }
    }

    AsyncFunction("pinnedFetch") { (url: String, options: FetchInit, pin: String?, promise: Promise) in
      let timeoutMs = options.timeoutMs ?? 15_000
      let request = PinnedRequest(
        url: url,
        method: options.method ?? "GET",
        headers: options.headers ?? [:],
        body: options.body,
        timeout: max(1, timeoutMs / 1000),
        pin: pin
      )
      PinnedFetcher.fetch(request) { result in
        switch result {
        case .success(let response):
          promise.resolve(response.asDictionary)
        case .failure(let failure):
          promise.reject(failure.code, failure.message)
        }
      }
    }

    AsyncFunction("secureSet") { (key: String, value: String, promise: Promise) in
      do {
        try SharedKeychain.set(Data(value.utf8), service: DmShared.secureService, account: key)
        promise.resolve()
      } catch {
        promise.reject("SECURE_STORE", "Keychain write failed: \(error)")
      }
    }

    AsyncFunction("secureGet") { (key: String, promise: Promise) in
      do {
        let data = try SharedKeychain.get(service: DmShared.secureService, account: key)
        promise.resolve(data.flatMap { String(data: $0, encoding: .utf8) })
      } catch {
        promise.reject("SECURE_STORE", "Keychain read failed: \(error)")
      }
    }

    AsyncFunction("secureDelete") { (key: String, promise: Promise) in
      do {
        try SharedKeychain.delete(service: DmShared.secureService, account: key)
        promise.resolve()
      } catch {
        promise.reject("SECURE_STORE", "Keychain delete failed: \(error)")
      }
    }

    AsyncFunction("registerPush") { (promise: Promise) in
      let keys: PushKeyMaterial
      do {
        keys = try PushKeyMaterial.loadOrCreate()
      } catch {
        promise.reject("REGISTRATION_FAILED", "Could not store the push keys: \(error)")
        return
      }
      PushRegistrar.shared.register { result in
        switch result {
        case .success(let token):
          promise.resolve([
            "platform": "ios",
            "deviceToken": token,
            "p256dh": Base64URL.encode(keys.publicKey),
            "auth": Base64URL.encode(keys.auth),
          ])
        case .failure(let failure):
          promise.reject(failure.code, failure.message)
        }
      }
    }

    AsyncFunction("unregisterPush") { (promise: Promise) in
      PushRegistrar.shared.unregister()
      PushKeyMaterial.delete()
      promise.resolve()
    }

    AsyncFunction("getInitialNotification") { (promise: Promise) in
      DispatchQueue.main.async {
        promise.resolve(NotificationRouter.shared.takeInitial())
      }
    }

    AsyncFunction("updateWidgetSnapshot") { (json: String, promise: Promise) in
      guard WidgetStore.save(json: json) else {
        promise.reject("INVALID_SNAPSHOT", "The widget snapshot is not valid JSON of the expected shape")
        return
      }
      WidgetCenter.shared.reloadTimelines(ofKind: WidgetStore.kind)
      promise.resolve()
    }
  }
}
