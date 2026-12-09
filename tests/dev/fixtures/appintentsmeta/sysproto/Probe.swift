import AppIntents
struct I_AudioPlaybackIntent: AppIntent, AudioPlaybackIntent {
    static var title: LocalizedStringResource = "T AudioPlaybackIntent"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_AudioRecordingIntent: AppIntent, AudioRecordingIntent {
    static var title: LocalizedStringResource = "T AudioRecordingIntent"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_LiveActivityIntent: AppIntent, LiveActivityIntent {
    static var title: LocalizedStringResource = "T LiveActivityIntent"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_ForegroundContinuableIntent: AppIntent, ForegroundContinuableIntent {
    static var title: LocalizedStringResource = "T ForegroundContinuableIntent"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_ProgressReportingIntent: AppIntent, ProgressReportingIntent {
    static var title: LocalizedStringResource = "T ProgressReportingIntent"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_CameraCaptureIntent: AppIntent, CameraCaptureIntent {
    static var title: LocalizedStringResource = "T CameraCaptureIntent"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_PushToTalkTransmissionIntent: AppIntent, PushToTalkTransmissionIntent {
    static var title: LocalizedStringResource = "T PushToTalkTransmissionIntent"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_UndoableIntent: AppIntent, UndoableIntent {
    static var title: LocalizedStringResource = "T UndoableIntent"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_SystemIntent: AppIntent, SystemIntent {
    static var title: LocalizedStringResource = "T SystemIntent"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_DeprecatedAppIntent: AppIntent, DeprecatedAppIntent {
    static var title: LocalizedStringResource = "T DeprecatedAppIntent"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_Both: AudioPlaybackIntent, LiveActivityIntent {
    static var title: LocalizedStringResource = "Both"
    func perform() async throws -> some IntentResult { .result() }
}
struct I_Open: AudioPlaybackIntent {
    static var title: LocalizedStringResource = "Open"
    static var openAppWhenRun = true
    func perform() async throws -> some IntentResult { .result() }
}
struct I_Rev: LiveActivityIntent, AudioPlaybackIntent, UndoableIntent, AudioRecordingIntent {
    static var title: LocalizedStringResource = "Rev"
    func perform() async throws -> some IntentResult { .result() }
}
