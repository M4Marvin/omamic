package audio.omamic

import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable

// The foss build ships no ads and no donation strip.
internal object Ads {
    fun start(activity: ComponentActivity) = Unit
}

@Composable
internal fun AdBanner() = Unit

// The foss flavor has no ad SDK, so there are no privacy choices to offer.
@Composable
internal fun StoreOptions() = Unit
