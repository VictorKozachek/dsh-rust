import Foundation

/// Простейший перехват SIGINT: разбудить ожидание в main.
func signalSignal(_ signalNumber: Int32, _ semaphore: DispatchSemaphore) {
    signal(signalNumber, SIG_IGN)
    let source = DispatchSource.makeSignalSource(signal: signalNumber, queue: .global())
    source.setEventHandler { semaphore.signal() }
    source.resume()
    // Держим источник живым: он нужен до конца процесса.
    sources.append(source)
}

nonisolated(unsafe) var sources: [DispatchSourceSignal] = []
