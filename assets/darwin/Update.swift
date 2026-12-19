import AppKit
import Sparkle

// Rust checks the signed offer and owns consent. Sparkle owns validation,
// installation and relaunch. Wait for the desktop to finish editing and syncing.
@MainActor
@objc(PMUpdate)
final class PMUpdate: NSObject, SPUUserDriver {
    private static let instance = PMUpdate()
    private lazy var updater = SPUUpdater(hostBundle: .main, applicationBundle: .main,
                                         userDriver: self, delegate: nil)
    private var started = false
    private var version = ""
    private var url = ""
    private var failed = false
    private var installing = false
    private var pending: ((SPUUserUpdateChoice) -> Void)?

    @objc(startVersion:url:)
    static func start(version: String, url: String) -> Bool {
        let driver = instance
        if !driver.started {
            do { try driver.updater.start() }
            catch { return false }
            driver.started = true
        }
        guard driver.updater.canCheckForUpdates else { return false }
        driver.version = version
        driver.url = url
        driver.failed = false
        driver.installing = false
        driver.updater.checkForUpdates()
        return true
    }
    @objc static var status: Int {
        instance.failed ? -1 : (instance.pending == nil ? 0 : 1)
    }
    @objc static func install() {
        let reply = instance.pending
        instance.pending = nil
        instance.installing = true
        reply?(.install)
    }
    func show(_ request: SPUUpdatePermissionRequest, reply: @escaping (SUUpdatePermissionResponse) -> Void) {
        reply(SUUpdatePermissionResponse(automaticUpdateChecks: false, sendSystemProfile: false))
    }
    func showUserInitiatedUpdateCheck(cancellation: @escaping () -> Void) {}
    func showUpdateFound(with appcastItem: SUAppcastItem, state: SPUUserUpdateState,
                         reply: @escaping (SPUUserUpdateChoice) -> Void) {
        guard appcastItem.versionString == version, appcastItem.fileURL?.absoluteString == url else {
            failed = true
            reply(.dismiss)
            return
        }
        reply(.install)
    }
    func showUpdateReleaseNotes(with downloadData: SPUDownloadData) {}
    func showUpdateReleaseNotesFailedToDownloadWithError(_ error: Error) {}
    func showUpdateNotFoundWithError(_ error: Error, acknowledgement: @escaping () -> Void) {
        failed = true
        acknowledgement()
    }
    func showUpdaterError(_ error: Error, acknowledgement: @escaping () -> Void) {
        pending = nil
        failed = true
        acknowledgement()
    }
    func showDownloadInitiated(cancellation: @escaping () -> Void) {}
    func showDownloadDidReceiveExpectedContentLength(_ length: UInt64) {}
    func showDownloadDidReceiveData(ofLength length: UInt64) {}
    func showDownloadDidStartExtractingUpdate() {}
    func showExtractionReceivedProgress(_ progress: Double) {}
    func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) {
        pending = reply
    }
    func showInstallingUpdate(withApplicationTerminated terminated: Bool, retryTerminatingApplication: @escaping () -> Void) {}
    func showUpdateInstalledAndRelaunched(_ relaunched: Bool, acknowledgement: @escaping () -> Void) {
        acknowledgement()
    }
    func dismissUpdateInstallation() {
        pending = nil
        if !installing { failed = true }
    }
}
