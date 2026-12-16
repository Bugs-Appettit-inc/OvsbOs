// Stub das 10 definicoes de WebCore::PlatformMediaSession que o build
// VIDEO=OFF / WEB_AUDIO=OFF exclui.
//
// Motivo: Source/WebCore/platform/audio/PlatformMediaSession.cpp inteiro
// esta dentro de `#if ENABLE(VIDEO) || ENABLE(WEB_AUDIO)` (linha 29),
// e este build tem os dois OFF (workaround do bug upstream VideoFrame /
// WebCodecs, commits 4cb13b3 e 7abf314). O .cpp entao compila para vazio
// (952 bytes, zero simbolos). O PlatformMediaSessionManager (compilado
// incondicionalmente) referencia os metodos da classe base, e o link
// estatico do Surf os mantem via --gc-sections, gerando 10 undefined
// references. O MiniBrowser nao bate nisso porque o --gc-sections dele
// descarta as secoes do manager (nada do conjunto mantido as referencia).
//
// As implementacoes abaixo sao as mesmas do .cpp original (forwarders
// para o client), exceto begin/endInterruption e pauseSession, que no
// original mexem no stack de interrupcao / estado: aqui sao no-ops, pois
// sem VIDEO nem WEB_AUDIO nao existe sessao de midia real para
// interromper. Quando VIDEO voltar a ON, este stub deve ser REMOVIDO
// (o .cpp real volta a compilar e os simbolos duplicariam).
//
// Compilacao: usar a mesma linha de compile do WebCore (ver
// tools/webkit-build/install-sysroot.py, funcao build_media_session_stub)
// e anexar o .o resultante a libWebCore.a do sysroot.

#include "config.h"
#include "PlatformMediaSession.h"

namespace WebCore {

void PlatformMediaSession::beginInterruption(InterruptionType)
{
    // No-op: sem VIDEO/WEB_AUDIO nao ha sessao para interromper.
}

void PlatformMediaSession::endInterruption(OptionSet<EndInterruptionFlags>)
{
    // No-op: ver beginInterruption.
}

void PlatformMediaSession::pauseSession()
{
    // No-op: ver beginInterruption.
}

void PlatformMediaSession::stopSession()
{
    // No-op: ver beginInterruption.
}

PlatformMediaSession::MediaType PlatformMediaSession::mediaType() const
{
    return m_client.mediaType();
}

PlatformMediaSession::MediaType PlatformMediaSession::presentationType() const
{
    return m_client.presentationType();
}

bool PlatformMediaSession::canReceiveRemoteControlCommands() const
{
    return m_client.canReceiveRemoteControlCommands();
}

bool PlatformMediaSession::supportsSeeking() const
{
    return m_client.supportsSeeking();
}

bool PlatformMediaSession::canProduceAudio() const
{
    return m_client.canProduceAudio();
}

WeakPtr<PlatformMediaSession> PlatformMediaSession::selectBestMediaSession(const Vector<WeakPtr<PlatformMediaSession>>& sessions, PlaybackControlsPurpose purpose)
{
    return client().selectBestMediaSession(sessions, purpose);
}

} // namespace WebCore
