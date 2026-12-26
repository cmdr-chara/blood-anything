# Regex builder setters: confronto 177 → 192 corpi

Base di confronto: i 177 corpi regex già presenti nel ramo comune dopo l'integrazione di reserve/chars. Sul branch Free il crate regex arriva a 192 corpi tradotti; il delta è un solo gruppo semantico di 15 corpi.

## Commit minimi

| Gruppo | Commit minimi | Delta regex |
|---|---|---:|
| Builder parziali consumati da MIR esterno e aggiornamento funzionale della stessa vista | `7fd68e57fc6c16106184e5f6176dad1a8cd7bb36` | +15 |

Il gruppo non dipende dai commit successivi su formattazione. I commit precedenti della serie sono infrastruttura già integrata o non cambiano questo delta; il commit elencato è quello che trasforma i 15 corpi da TODO a tradotti rispetto al suo genitore.

## Corpi e copertura

| Corpo reale | Ruolo | Copertura Rust/Blood |
|---|---|---|
| `builders::Builder::line_terminator` | aggiorna `metac.line_terminator` e `syntaxc.line_terminator` | coperto tramite tutte e 4 le famiglie pubbliche |
| `builders::Builder::size_limit` | aggiorna `metac.nfa_size_limit` | coperto tramite tutte e 4 le famiglie pubbliche |
| `builders::Builder::dfa_size_limit` | aggiorna `metac.hybrid_cache_capacity` | coperto tramite tutte e 4 le famiglie pubbliche |
| `builders::string::RegexBuilder::line_terminator` | delega pubblica string/Regex | nativo diretto |
| `builders::string::RegexBuilder::size_limit` | delega pubblica string/Regex | nativo diretto |
| `builders::string::RegexBuilder::dfa_size_limit` | delega pubblica string/Regex | nativo diretto |
| `builders::string::RegexSetBuilder::line_terminator` | delega pubblica string/RegexSet | nativo diretto |
| `builders::string::RegexSetBuilder::size_limit` | delega pubblica string/RegexSet | nativo diretto |
| `builders::string::RegexSetBuilder::dfa_size_limit` | delega pubblica string/RegexSet | nativo diretto |
| `builders::bytes::RegexBuilder::line_terminator` | delega pubblica bytes/Regex | nativo diretto |
| `builders::bytes::RegexBuilder::size_limit` | delega pubblica bytes/Regex | nativo diretto |
| `builders::bytes::RegexBuilder::dfa_size_limit` | delega pubblica bytes/Regex | nativo diretto |
| `builders::bytes::RegexSetBuilder::line_terminator` | delega pubblica bytes/RegexSet | nativo diretto |
| `builders::bytes::RegexSetBuilder::size_limit` | delega pubblica bytes/RegexSet | nativo diretto |
| `builders::bytes::RegexSetBuilder::dfa_size_limit` | delega pubblica bytes/RegexSet | nativo diretto |

Le 3 funzioni private non sono invocabili dall'esterno del package Blood perché sono `priv`; sono però eseguite dalle 12 deleghe pubbliche, quindi ogni corpo reale è coperto almeno una volta in ciascuna famiglia che lo usa.

Validazione: `benchmarks/body_coverage/regex_builder_setters.py` costruisce un oracolo Rust temporaneo contro il checkout pinned di regex, estrae i valori osservabili dal `Debug` dei builder, genera le asserzioni Blood con quegli stessi valori e esegue `blood test --engine native` con `BLOOD_NO_VERDICT_CACHE=1` e database nuovo. Risultato sulla traduzione del branch Free: `executed=4 passed=4 refused=0`. I casi coprono anche riuso del receiver dopo ogni chiamata perché le tre impostazioni sono applicate in sequenza alla stessa vista builder.

Limite: i costruttori pubblici `new` e `build` restano TODO; il test costruisce la vista parziale con gli stessi valori di default del builder Rust pinned e valida soltanto i setter tradotti.
