# rust-exception: existing 동등성 틀의 파이썬 쪽 드라이버들이 함께 쓰는 도우미다(파이썬 참조를 부르는 쪽).
"""부모(동등성 틀)가 먼저 죽어도 드라이버가 남지 않게 하는 마감 시계.

환경 변수 PARITY_DEADLINE_SECONDS(초)가 있으면 그 시간이 지났을 때 스스로 끝난다(종료 코드 124).
동등성 틀은 자기 제한시간에 드라이버를 직접 끄고, 이 마감은 그보다 조금 늦게 잡는다.
그래서 이 시계가 실제로 쓰이는 것은 틀이 강제로 끝나 드라이버만 남았을 때뿐이다.
"""
import os
import threading

EXIT_CODE = 124


def arm():
    """마감 시계를 건다. 환경 변수가 없거나 0 이하이거나 수가 아니면 걸지 않고 None을 돌려준다."""
    try:
        seconds = float(os.environ.get('PARITY_DEADLINE_SECONDS', ''))
    except ValueError:
        return None
    if not seconds > 0:
        return None
    timer = threading.Timer(seconds, os._exit, args=(EXIT_CODE,))
    timer.daemon = True
    timer.start()
    return timer
