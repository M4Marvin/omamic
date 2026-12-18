package audio.omamic

import android.content.Context
import androidx.annotation.StringRes
import audio.omamic.native.Failure

internal data class UiText(@param:StringRes val id: Int, val args: List<Any> = emptyList()) {
    fun resolve(context: Context): String {
        val resolvedArgs = args.map { if (it is UiText) it.resolve(context) else it }
        return context.getString(id, *resolvedArgs.toTypedArray())
    }
}

internal class UserFacingException(val text: UiText) : Exception()

internal fun Throwable.reason(): String = message ?: javaClass.simpleName

internal fun Throwable.text(): UiText =
    when (this) {
        is UserFacingException -> text
        is Failure -> failureText(this)
        else -> UiText(R.string.failure_internal)
    }
