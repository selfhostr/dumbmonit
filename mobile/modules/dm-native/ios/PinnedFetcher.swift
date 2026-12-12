import Foundation

struct PinnedRequest {
  var url: String
  var method: String = "GET"
  var headers: [String: String] = [:]
  var body: String?
  var timeout: TimeInterval = 15
  var pin: String?
}

struct PinnedResult {
  let status: Int
  let headers: [String: String]
  let body: String

  var asDictionary: [String: Any] { ["status": status, "headers": headers, "body": body] }
}

struct PinnedFailure: Error {
  /// PIN_MISMATCH | NETWORK | TIMEOUT
  let code: String
  let message: String
}

/// One HTTP exchange over its own ephemeral URLSession: no cookies, no cache,
/// no redirects. With a pin, the server is trusted only if its leaf
/// certificate's public key hashes to the pin (self-signed accepted through
/// the pin only; the hostname is not checked, the key is what identifies the
/// server). Without a pin, the system's validation applies.
final class PinnedFetcher: NSObject, URLSessionTaskDelegate {
  private let expectedPin: String?
  private var pinMismatch = false
  private let lock = NSLock()

  private init(pin: String?) {
    self.expectedPin = pin
  }

  static func fetch(_ request: PinnedRequest, completion: @escaping (Result<PinnedResult, PinnedFailure>) -> Void) {
    guard let url = URL(string: request.url), let scheme = url.scheme?.lowercased(), scheme == "https" || scheme == "http" else {
      completion(.failure(PinnedFailure(code: "NETWORK", message: "Invalid URL")))
      return
    }
    var pin: String?
    if scheme == "https", let given = request.pin, !given.isEmpty {
      guard SpkiPin.digest(ofPin: given) != nil else {
        completion(.failure(PinnedFailure(code: "PIN_MISMATCH", message: "Invalid pin")))
        return
      }
      pin = given
    }

    var urlRequest = URLRequest(url: url)
    urlRequest.httpMethod = request.method.uppercased()
    urlRequest.httpShouldHandleCookies = false
    urlRequest.cachePolicy = .reloadIgnoringLocalAndRemoteCacheData
    urlRequest.timeoutInterval = request.timeout
    for (name, value) in request.headers where name.lowercased() != "cookie" {
      urlRequest.setValue(value, forHTTPHeaderField: name)
    }
    if let body = request.body { urlRequest.httpBody = Data(body.utf8) }

    let configuration = URLSessionConfiguration.ephemeral
    configuration.httpCookieStorage = nil
    configuration.httpCookieAcceptPolicy = .never
    configuration.httpShouldSetCookies = false
    configuration.urlCache = nil
    configuration.urlCredentialStorage = nil
    configuration.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
    configuration.timeoutIntervalForRequest = request.timeout
    configuration.timeoutIntervalForResource = request.timeout
    configuration.waitsForConnectivity = false

    let delegate = PinnedFetcher(pin: pin)
    let session = URLSession(configuration: configuration, delegate: delegate, delegateQueue: nil)
    let task = session.dataTask(with: urlRequest) { data, response, error in
      defer { session.finishTasksAndInvalidate() }
      if let error {
        if delegate.didMismatch {
          completion(.failure(PinnedFailure(code: "PIN_MISMATCH", message: "The server certificate does not match the pin")))
        } else if (error as? URLError)?.code == .timedOut {
          completion(.failure(PinnedFailure(code: "TIMEOUT", message: "The request timed out")))
        } else {
          completion(.failure(PinnedFailure(code: "NETWORK", message: error.localizedDescription)))
        }
        return
      }
      guard let http = response as? HTTPURLResponse else {
        completion(.failure(PinnedFailure(code: "NETWORK", message: "No HTTP response")))
        return
      }
      var headers: [String: String] = [:]
      for (name, value) in http.allHeaderFields {
        headers[String(describing: name).lowercased()] = String(describing: value)
      }
      let body = data.map { String(decoding: $0, as: UTF8.self) } ?? ""
      completion(.success(PinnedResult(status: http.statusCode, headers: headers, body: body)))
    }
    task.resume()
  }

  private var didMismatch: Bool {
    lock.lock()
    defer { lock.unlock() }
    return pinMismatch
  }

  private func markMismatch() {
    lock.lock()
    pinMismatch = true
    lock.unlock()
  }

  // Server trust: also delivered here when the session-level method is absent.
  func urlSession(
    _ session: URLSession,
    task: URLSessionTask,
    didReceive challenge: URLAuthenticationChallenge,
    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
  ) {
    guard
      challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
      let trust = challenge.protectionSpace.serverTrust
    else {
      completionHandler(.performDefaultHandling, nil)
      return
    }
    guard let expectedPin else {
      completionHandler(.performDefaultHandling, nil)
      return
    }
    let chain = (SecTrustCopyCertificateChain(trust) as? [SecCertificate]) ?? []
    if let leaf = chain.first, SpkiPin.matches(pin: expectedPin, certificate: SecCertificateCopyData(leaf) as Data) {
      completionHandler(.useCredential, URLCredential(trust: trust))
    } else {
      markMismatch()
      completionHandler(.cancelAuthenticationChallenge, nil)
    }
  }

  // 3xx are returned to the caller, never followed.
  func urlSession(
    _ session: URLSession,
    task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest,
    completionHandler: @escaping (URLRequest?) -> Void
  ) {
    completionHandler(nil)
  }
}
