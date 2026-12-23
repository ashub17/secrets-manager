//! Popular websites, offered when adding a login.

pub struct Site {
    pub name: &'static str,
    pub url: &'static str,
}

/// Sites matching what's been typed, most popular first.
pub fn matching(query: &str) -> impl Iterator<Item = &'static Site> + use<> {
    let query = query.trim().to_lowercase();
    SITES
        .iter()
        .filter(move |site| site.name.to_lowercase().contains(&query))
}

macro_rules! sites {
    ($($name:literal $url:literal)*) => {
        const SITES: &[Site] = &[$(Site { name: $name, url: concat!("https://", $url) }),*];
    };
}

sites! {
    "Google" "accounts.google.com"
    "Facebook" "www.facebook.com"
    "Instagram" "www.instagram.com"
    "Amazon" "www.amazon.com"
    "Netflix" "www.netflix.com"
    "Microsoft" "account.microsoft.com"
    "Apple" "account.apple.com"
    "GitHub" "github.com/login"
    "LinkedIn" "www.linkedin.com"
    "X (Twitter)" "x.com"
    "WhatsApp" "web.whatsapp.com"
    "YouTube" "www.youtube.com"
    "Reddit" "www.reddit.com"
    "Spotify" "accounts.spotify.com"
    "Discord" "discord.com/login"
    "PayPal" "www.paypal.com"
    "ChatGPT" "chatgpt.com"
    "Claude" "claude.ai"
    "TikTok" "www.tiktok.com"
    "Pinterest" "www.pinterest.com"
    "Snapchat" "accounts.snapchat.com"
    "Telegram" "web.telegram.org"
    "Twitch" "www.twitch.tv"
    "Yahoo" "login.yahoo.com"
    "Proton" "account.proton.me"
    "Zoom" "zoom.us"
    "Slack" "slack.com/signin"
    "Dropbox" "www.dropbox.com"
    "Notion" "www.notion.so"
    "Canva" "www.canva.com"
    "Adobe" "account.adobe.com"
    "Figma" "www.figma.com"
    "Trello" "trello.com"
    "Atlassian" "id.atlassian.com"
    "GitLab" "gitlab.com/users/sign_in"
    "Bitbucket" "bitbucket.org"
    "Stack Overflow" "stackoverflow.com"
    "npm" "www.npmjs.com/login"
    "Docker Hub" "hub.docker.com"
    "AWS" "console.aws.amazon.com"
    "Azure" "portal.azure.com"
    "Google Cloud" "console.cloud.google.com"
    "Cloudflare" "dash.cloudflare.com"
    "DigitalOcean" "cloud.digitalocean.com"
    "Vercel" "vercel.com/login"
    "Netlify" "app.netlify.com"
    "Heroku" "id.heroku.com"
    "Stripe" "dashboard.stripe.com"
    "Shopify" "accounts.shopify.com"
    "WordPress" "wordpress.com"
    "GoDaddy" "www.godaddy.com"
    "Namecheap" "www.namecheap.com"
    "Steam" "store.steampowered.com/login"
    "Epic Games" "www.epicgames.com"
    "PlayStation" "www.playstation.com"
    "Xbox" "www.xbox.com"
    "Nintendo" "accounts.nintendo.com"
    "Disney+" "www.disneyplus.com"
    "Prime Video" "www.primevideo.com"
    "eBay" "www.ebay.com"
    "Etsy" "www.etsy.com"
    "Flipkart" "www.flipkart.com"
    "Walmart" "www.walmart.com"
    "Airbnb" "www.airbnb.com"
    "Booking.com" "www.booking.com"
    "Uber" "auth.uber.com"
    "Coursera" "www.coursera.org"
    "Udemy" "www.udemy.com"
    "Duolingo" "www.duolingo.com"
    "Medium" "medium.com"
    "Quora" "www.quora.com"
    "Wikipedia" "www.wikipedia.org"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_sites() {
        assert_eq!(
            matching("netf").next().unwrap().url,
            "https://www.netflix.com"
        );
        assert!(matching("no such site").next().is_none());
    }
}
