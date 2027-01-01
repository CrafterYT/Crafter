# OmniRoute with Crafter

Crafter asks OmniRoute for one name, `crafter`, and OmniRoute chooses the model. Without a combo
of that name, Crafter goes on with OmniRoute's own `auto/best-free`. On 2026-12-26 that mix used
only OpenRouter's free models, which share 50 requests a day. One task of the Hand can use up 20
or more, so the day's share was gone within an hour.

The combo is made once, with the free models that work for the account:

```powershell
omniroute combo create crafter --strategy priority --model antigravity/gemini-4-hydrogen-low --model antigravity/gemini-4-hydrogen-medium --model antigravity/gemini-4-hydrogen-high --model openrouter/nvidia/nemotron-3.5-lightning:free --model openrouter/nvidia/nemotron-3-ultra-550b-a55b:free --model openrouter/google/gemma-4-31b-it:free
```

Then set two things of it in OmniRoute's dashboard, under Combos: the time limit for each target
to 15 seconds, and no retries. Google's free models often say that they are busy, and OmniRoute
otherwise waits for the same one for up to a minute.

- `antigravity` needs a sign-in with a Google account in the dashboard. Of its models, only
  Gemini 4 Hydrogen answered on the free plan. `ANTIGRAVITY_CREDITS` stays `off`, so nothing is paid.
- To use another combo or model, write its name into `settings.toml`: `[route.omniroute]`,
  `model = "..."`. What you write there yourself may cost money.
