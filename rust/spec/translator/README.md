# Translator golden cases

`cases.jsonl` is the oracle for `src/bq/translator`: one line per call into the Java
`SqlDialectTranslator` (arguments, callback answers, result or error), replayed by
`src/bq/translator/golden.rs`. Each line was recorded from Java, never edited by hand.

`floci-gcp-oracle.patch` holds the Java side, which no longer has a checkout:
the recorder (`TranslatorGolden`, `TranslatorRec`, `TranslatorCorpusRecorder`), the golden and unit
tests, the gap corpus that covers branches the unit tests miss (`translator-gap/`), and
`bin/translator-golden.sh`. To record again:

```bash
git clone https://github.com/floci-io/floci-gcp && cd floci-gcp
git checkout 8c909f5fa74e81489b4e7d93f9144bfc75582337
git apply <bigquery-rs>/rust/spec/translator/floci-gcp-oracle.patch
bin/translator-golden.sh            # needs JDK 25 + Maven; writes the golden file
```

A private corpus (real queries) is replayed with `TRANSLATOR_GOLDEN_PRIVATE=<file> cargo test golden_private_corpus`.
It stays outside this repository.
