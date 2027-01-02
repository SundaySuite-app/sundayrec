# Endringslogg

Merkbare endringer for deg som bruker SundayRec. Eldre utgivelser enn v0.9.0 er
dokumentert i [utgivelsene på GitHub](https://github.com/SundaySuite-app/sundayrec/releases).

## v0.40.0 — tryggere planlagt start og filbytte

En ny gjennomgang fant noen sjeldne feil i planleggeren og i delingen av lange
opptak. Skjermene ser ut som før.

- **Planlagte opptak.** Et opptak kan ikke lenger bli hoppet over fordi
  starttidspunktet passerte akkurat mellom to kontroller.
- **Lange opptak.** Når opptaket deles i en ny fil og disken er treg, fortsetter
  det i en egen fil i stedet for å skrive over lyd. Delingen regnes fra da delen
  begynte, også etter at lydkortet har vært borte et øyeblikk.
- **Dvale.** Automatisk stopp følger klokka også når maskinen har sovet.
- **Tekster.** Hjelpetekstene peker på innstillinger som finnes, og nevner
  Windows-innstillinger på Windows.
- **Under panseret.** Pakkene appen bygger på er oppdatert.

## v0.39.0 — feil rettet etter en full gjennomgang

Hele appen er gått gjennom på nytt, og over tjue feil er rettet. Skjermene ser
ut som før.

- **Opptak.** Åpner ikke lydkortet når opptaket deles i en ny fil, prøver appen
  igjen i stedet for å avslutte. Den bytter aldri til en annen mikrofon
  underveis. Mislykkes den separate lydfila, får du lyden som WAV. Faller lyden
  ut, faller nivåmåleren til bunn i stedet for å bli stående.
- **Planlagte opptak.** Kan ikke planen leses når maskinen våkner, prøver appen
  igjen innen et halvt minutt. Et kort opptak som alt var over da maskinen
  våknet, meldes som tapt. Slår du Varsel av, kommer heller ikke påminnelsen.
- **Kamera.** Kameralista viser ikke lenger et kamera som valgt før du har valgt
  det. Kobler du til et kamera mens appen er åpen, dukker det opp i lista.
- **Ledig plass.** «Plass til …» viser nå et lavere og riktig tall. Lyden tar mer
  plass mens opptaket går, og video er regnet med.
- **Bibliotek og papirkurv.** Papirkurven følger med når du bytter
  opptaksmappe. Klippene følger opptaket når det slettes og gjenopprettes. Kan
  ikke et opptak føres inn i biblioteket, prøver appen igjen og sier fra.
- **Innstillinger.** «Prøv igjen» virker når innstillingene ikke kunne leses.
- **Avspilling.** Et hopp eller et klipp går ikke lenger tapt når du endrer noe
  i samme øyeblikk.
- **Engelsk.** Notatene i biblioteket og «Neste opptak» i menylinja følger
  språket.

## v0.38.0 — mindre tekst, ro når alt er bra

Etter en gjennomgang av hver skjerm er mye forklarende tekst borte. Er alt i
orden, står det lite eller ingenting. Går noe galt, sier appen fra. Mer
forklaring står i verktøytips når du holder musa over.

- **Menylinja (Mac).** Ikonet er et hvitt kors med lydbølger, som de andre
  ikonene der. Mens du tar opp, blir det rødt.
- **Opptak.** «Klar · god plass» er borte. Uten lydkilde står det bare «Velg
  lydkilde». Finner appen ikke lydkortet, står navnet på én linje med «Søk
  igjen» under. Kameraet slår du av og på rett i kildepillen.
- **Statuslinja.** Når du er klar, er den bare en grønn prikk.
- **Lydarket.** Alt står fremme, uten «Mer»-knapp, og hver kvalitet viser
  filformatet, for eksempel «MP3 · 256 kbps».
- **Ukeplanen.** Trykker du på Varsel eller Vekk, åpner det et panel under
  flisene. For varsel velger du når det skal komme, og du ser om macOS eller
  Windows slipper det gjennom. Sender du et testvarsel, spør appen om det kom
  fram. Er varsler blokkert, blir flisa rød. Gikk du glipp av et opptak, er
  blokka dempet rød med et «!». Tekst i små blokker kuttes ikke lenger.
- **Redigering.** Du kan avvise alle forslagene til stillhet med ett trykk.
- **Tannhjulet.** «Automatisk» står synlig ved oppdateringsbryteren, og
  oppdateringsteksten er kortere. Lisensene vises i mørkt, lesbart tema, og
  ASIO-merknaden står der.

## v0.37.0 — stille lydmodus: ingen kameraboks, færre ord

Uten kamera sto det en stor tom boks på Opptak, og flere steder sto det
forklaringer du ikke trengte. Nå er Opptak rolig når du bare tar opp lyd, og
forklaringene kommer når du holder musa over noe.

- **Lydmodus.** Uten kamera er boksen og «Ingen kamerabilde – bare lyd» borte.
  Startknappen, kilden og lydmåleren står midt på. Kameraknappen er et lite
  ikon oppe til venstre, og pila for kameravalg vises bare når kameraet er på.
- **Kamera på.** Startknappen glir til høyre, og bildet vokser fram fra
  kameraknappen. Slår du kameraet av, krymper bildet inn igjen.
- **Færre ord.** Kameravalget er bare «Kamera» og «Behold separat lydfil».
  «Mellomromstasten starter opptaket» og andre forklaringer står nå som
  verktøytips. Advarsler og feilmeldinger står der de sto.
- **Lite vindu.** Startknappen krymper når det er trangt, så lydmåleren aldri
  havner oppå ukelista, og den røde prikken er alltid rund. Uten valgt lydkilde
  vises ingen måler.

## v0.36.1 — to små rettelser til låst skjerm

- **Ingen blink ved oppstart.** Med «Åpne maksimert» av åpner vinduet rett i
  vanlig størrelse; før viste det seg maksimert et øyeblikk og krympet så.
- **Klarstatus på Opptak.** Når ingen varsler står ute, sier linja øverst
  «Klar til opptak · plass til …» i stedet for å stå tom.

## v0.36.0 — låst skjerm: alt har fast plass, og appen åpner stort

Du måtte rulle for å finne verktøyene, og vinduet åpnet halvstort. Nå er hver
skjerm låst: siden ruller aldri, og det du ikke trenger hele tida ligger i gardiner.

- **Åpner maksimert.** Kan slås av i Innstillinger («Åpne maksimert når appen
  starter»); da åpner vinduet i vanlig størrelse midt på skjermen.
- **Opptak.** Kamerabildet har fast plass til venstre, startknappen og lydmåleren
  til høyre. Varsler står i én fast linje øverst; flere varsler samles bak «+N».
  Ukeplanen er en list nederst som dras opp som gardin, og kildene kommer fra høyre.
- **Redigering.** Video og bølgeform deler høyden; avspilling og verktøyraden står
  alltid nederst. Ny «Klipp»-knapp. «Lyd» åpner en gardin med nivå, Podkastklar og
  målt lydnivå før og etter. Eksport er en gardin fra høyre. I et lite vindu blir
  alt tettere, og «Juster» og «Podkastklar» flytter inn i «Lyd …».
- **Nivåmåler og klipp.** En tynn L/R-måler viser det du hører (Før eller Etter),
  med toppmerke og tall. Røde merker i bølgeformen viser hvor opptaket klipper, og
  «Klipper · N» hopper til neste sted.
- **Klipp angres i bølgeformen.** Lista over klipp og «Angre alle klipp» er borte;
  hvert klipp har sin egen angre-knapp, og punktum/komma hopper mellom klippene.
- **Bibliotek.** Overskrift og søk står fast, bare lista ruller, og valgt opptak
  vises i et panel til høyre med «Rediger».
- **Innstillinger** er en gardin fra høyre i stedet for et kort midt på skjermen.

## v0.35.0 — én redigeringsflate med Auto-nivå, rett til stabil

Redigeringen var to trinn i en smal spalte, og du hørte råopptaket mens du klippet.
Nå er alt på én bred flate, og det du hører er det du eksporterer.

- **Hele vinduet.** Redigeringen bruker hele bredden når vinduet er stort, og
  videoen blir større etter hvor høyt vinduet er.
- **Klipp og lyd på samme flate.** Fanen «Lyd» er borte; «Podkastklar lyd» ligger
  ved siden av klippeverktøyene.
- **Du hører den ferdige lyden.** Avspilling gir lyden slik den eksporteres. «Før» og
  «Etter» sammenligner med råopptaket. Avspillingen starter med en gang og glir over i
  den ferdige lyden når den er klar.
- **Auto-nivå.** Én knapp måler opptaket og løfter det til jevnt nivå (−16 LUFS, topper
  under −1 dBTP), og bølgeformen viser det. «Juster» finjusterer ±6 dB. Slår du av
  Auto-nivå, er «Juster» en vanlig forsterkning (−12 til +24 dB). Auto-nivå er på som
  standard, også når «Podkastklar lyd» er av.

### Også med

- **Styreflaten i redigeringen oppfører seg som den skal.** Et sveip over
  bølgeformen panorerer nå bare i tid. Før kunne et skrått sveip både flytte
  utsnittet og rulle siden, og et vannrett sveip gjorde ingenting, særlig over det
  gule vinduet. Nå virker både vannrett og loddrett sveip, Shift + musehjul
  panorerer, og knipe (pinch) zoomer rundt pekeren. Siden ruller ikke lenger med,
  og et vannrett sveip blir ikke «tilbake».
- **Utsnittet slåss ikke mot deg under avspilling.** Panorerer eller zoomer du
  bort mens det spilles, står utsnittet i ro til spillehodet er innenfor igjen
  (eller til du spiller av eller søker på nytt).

## v0.34.0 — jevnt videobilde du kan stole på, rett til stabil

Videobildet hakket under opptak, fordi forhåndsvisningen bevisst ble satt ned til fire
bilder i sekundet. Nå er det en monitor som viser akkurat det som tas opp.

- **Jevnt bilde under opptak.** Forhåndsvisningen går med kameraets egen rate, høyst
  30 bilder i sekundet, både før og under opptak. Må maskinen prioritere selve
  opptaket, demper bildet seg selv litt og tar seg opp igjen når det er ro. Opptaket
  påvirkes aldri.
- **Hele bildet, alltid.** Ingenting beskjæres. Rammen følger bildets kant, og klokka,
  målerne og kameranavnet ligger utenfor bildet når det er plass.
- **Formatet står på skjermen.** En liten merkelapp viser det som faktisk tas opp, for
  eksempel «1920×1080 · 16:9 · 30 fps». Gir kameraet noe annet enn det du har valgt,
  blir merkelappen gul og sier hva kameraet leverer.

## v0.33.0 — planlegger du kan stole på, rett til stabil

Planlagte opptak startet ikke alltid. Nå holder appen seg i live, vekker maskinen,
prøver igjen og sier fra når noe er galt. Hver planlagt tid kan dessuten ha egne valg.
Dette er første stabile slipp siden v0.30.1, så det tar også med «rent bord» (v0.31)
og «én flate» (v0.32) — se de to oppføringene under.

- **Appen avslutter ikke når noe er planlagt.** Lukker du vinduet, blir SundayRec
  liggende i menylinjen til neste planlagte opptak. Avslutter du fra menylinjen eller
  med Cmd+Q mindre enn et døgn før et opptak, spør appen først.
- **Vekking som varer.** På Mac legges en ukentlig vekking inn med ett
  administratorpassord, og den fornyes ikke bort etter 14 dager. Har maskinen alt en
  egen gjentakende strømplan, rører appen den ikke. På Windows ligger vekkingen som en
  oppgave i Oppgaveplanlegging, som også starter appen. Slår du av vekking eller
  avinstallerer, fjernes den.
- **Planleggeren merker at maskinen våknet** og tar opptaket med en gang, også når
  starten passerte mens den sov.
- **Tre forsøk før den gir opp.** En start som feiler prøves igjen, og mangler
  lydkortet, tas det opp fra standardmikrofonen med et varsel. Er det stille ett
  minutt etter start, får du et varsel (opptaket fortsetter).
- **Planhelse på ukestripa.** En grønn eller gul prikk viser om alt er klart: vekking,
  oppstart med maskinen, varsler, diskplass og lydkort. Hver feil har én knapp som
  retter den. «Test planen» tar et prøveopptak på ett minutt og viser en kvittering.
  De siste 20 planlagte opptakene står i en logg.
- **Varsler som alltid kommer:** når starten feiler, når opptaket er stille, når et
  opptak ble tapt (og hvorfor: appen var lukket eller maskinen sov), og når
  planleggeren henger. Er systemvarsler slått av, sier appen fra.
- **Egne valg per planlagt tid** under «Flere valg»: navn, video av/på med kamera og
  kvalitet (720p, 1080p, 1080p60), lydkvalitet, lydkilde, stopp ved stillhet, deling
  og før-opptak. En tid kan være **bare én gang**, eller **hoppe over** en dato.

## v0.32.0-beta.1 — én flate, til beta-ringen

Skjermene er bygd om rundt det du faktisk gjør: ta opp, rediger, eksporter og planlegg.
Det er to flater og et tannhjul, og nesten alle innstillinger står der du bruker dem.
Ingenting nytt samles inn, og ingenting er fjernet fra opptaket selv.

- **Ta opp er hele opptaksflaten.** Kilde-brikka øverst viser lydkortet og et lite nivå;
  trykk på den for å åpne **lydarket**: velg enhet og kanalpar, se et stort L/R-nivå, og
  under «Mer» velg lagringsmappe, kvalitet (God, Best, Arkiv) og fem fliser — Før
  (forhåndsbuffer), Stille (stopp ved lang stillhet), Del (del lange opptak), Rydd (slett
  gamle opptak) og Maks (lengste opptak, som ender på «Av»). Den store knappen puster
  mens den venter.
- **Kameraet fyller flaten.** Slår du på kamera, tar bildet hele skjermen, med nivået
  loddrett i kanten og en liten opptaksknapp over bildet. Den lille pila på
  kameraknappen velger kamera og om du vil ha en egen lydfil. Under opptak er bildet
  mindre og tegnes sjeldnere, så maskinen har mer å gå på.
- **Opptaksmodus viser bare opptaket.** En blinkende rød «Tar opp», en stor klokke (eller
  bildet med klokka som brikke), nivået og «Hold». **Hold den røde knappen i ett sekund
  for å stoppe** — et kort trykk gjør ingenting, og bekreftelsesdialogen er borte.
  Med tastatur holder du Mellomrom eller Enter. VoiceOver og Narrator får en bekreftelse
  i stedet, siden de ikke kan holde en knapp. Tab går bare mellom knappene i opptaksmodus.
- **«+30» og «∞» på planlagt stopp.** Har opptaket et planlagt stopp, står «Stopper 12:30»
  med «+30» (30 minutter til) og «∞» (stopp aldri av seg selv). Et manuelt opptak uten
  grense sier «Til du stopper».
- **Ukeplanen ligger nederst på Ta opp.** Den lille kalenderknappen åpner **ukestripa**:
  ukevisningen med blokkene du drar, og fire fliser — **Auto** (ta opp etter planen),
  **Oppstart** (start med maskinen), **Vekk** (vekk maskinen fra dvale, med prøv og
  logg i hjørnet) og **Varsel** (varsel når opptak starter og stopper, med status fra
  systemet og «Send testvarsel» i hjørnet). Stripa viser neste opptak og nedtellingen
  også når den er lukket. Står tidene men «Auto» er av, sier stripa det i stedet for å
  late som om det finnes et neste opptak, og «Auto» på uten tider lyser ikke.
- **Opptak har lista og redigeringen.** Hver rad har en liten bølgeform; papirkurven er et
  ikon oppe til høyre med antall. I redigeringen drar du over bølgeformen for å markere
  og trykker «Klipp» (angre finnes). Et videoopptak viser bildet stort, og det følger
  spillehodet.
- **Forslag om stillhet.** Én knapp i redigeringen viser lange stillheter som stiplede
  områder. Du godtar ett eller alle, eller avviser dem — ingenting klippes av seg selv.
- **Eksport er et ark fra siden.** Formatkort: MP3 «Podkast», WAV «Arkiv» og MP4 «Video»
  (bare når opptaket har bilde). Tre fliser: Podkastklar lyd, Intro og Outro (velg,
  bytt eller **fjern** filen i hjørnemenyen). FLAC er ikke lenger et valg i arket.
- **Tannhjulet** oppe til høyre er et kort over siden du kom fra: språk, oppdatering
  (se etter nå, kanal stabil/beta, automatisk), anonym statistikk, og Om (logg og lisenser).
- **Første gang er tre hint** oppå Ta opp: lydkilde (med lydporten), mappe og faste
  opptak. De kan nås med Tab selv mens lydarket står åpent.
- **Gamle lenker virker.** `?goto=plan`, innstillingsankrene for lyd, kvalitet, varsler og
  kamera, og menylinjen lander på flaten som nå har innstillingen.
- **Borte:** Plan som egen side, Innstillinger som side (Lyd, Kamera, Lagringsmappe,
  Varsler og Opptaksvalg bor nå i lydarket, kameraknappen og stripa), «Stoppe opptaket?»-
  dialogen, «+ 15 min» og «Avbryt» på planlagt stopp, og første-gang-veiviseren som sider.
- **Under panseret:** kamerabildet i hvile er 1280 piksler bredt med 12 bilder i sekundet
  og under opptak 640 piksler med 4; skallet bak opptaksmodus er avslått for tastatur og
  skjermleser mens opptaket går.

## v0.31.0-beta.1 — rent bord, til beta-ringen

SundayRec er skåret ned til det en frivillig bruker på en søndag: ta opp, rediger,
eksporter og planlegg. Alt annet er borte, og det er gjort med vilje.

- **Fire sider: Ta opp, Opptak, Plan og Innstillinger.** Ta opp har bare den store
  knappen, kilden og nivået, kameraet og linja om neste planlagte opptak. Opptak er lista
  over opptakene; et klikk åpner redigeringen på samme side (pila tilbake går til lista),
  «Eksporter» åpner eksporten som et ark i redigeringen, og papirkurven er en fane. Plan
  er ukevisningen (under). Lyd og kanaler, kamera, lagringsmappe, varsler, språk,
  oppdatering, personvern og logg ligger samlet under Innstillinger. Eksportsiden og
  «Sist redigert»-kortet er borte.
- **Første gang er tre steg:** lydkort og kanaler (med målerlinje; «Neste» åpnes først
  når SundayRec hører lyd, og «Fortsett uten lyd» er nødutgangen), lagringsmappe, og
  første faste opptak i ukevisningen. Den første tiden du legger inn slår på «Ta opp
  automatisk» og «Start automatisk med maskinen»; «Senere» hopper over steget. Språk
  følger maskinen og velges under Innstillinger.
- **Plan er en ukevisning.** Mandag til søndag som kolonner, tid nedover, og hvert faste
  opptak som en blokk. Dra i en tom flate for å legge til en tid, dra blokken for å flytte
  den (også til en annen dag), og dra i kanten for å endre start eller slutt, alt i
  kvarter. Et trykk på blokken åpner en liten redigering med eksakte klokkeslett og
  «Slett». Med tastatur flytter piltastene blokken, Skift + pil strekker den, Enter
  redigerer og Delete fjerner. Neste opptak er fremhevet, et opptak som ikke ble tatt opp
  denne uka er merket, dagens kolonne og «nå» er markert, og en tid over midnatt tegnes i
  to kolonner. To tider kan ikke overlappe. Erstatter skjemaet med én tid og lista «Flere
  tider». Bryterne «Ta opp automatisk» og «Start automatisk med maskinen» står over uka,
  og vekkingen av maskinen står under.
- **Én fast lydoppskrift: «Podkastklar lyd».** Lyd-steget i redigeringen har én bryter, på
  som standard: tydeligere stemme, jevnere lyd og riktig volum for podkast (−16 LUFS, uten
  at toppene går over taket). Av betyr lyden slik den ble tatt opp.
- **Intro og outro i eksportvinduet.** Under «Podkastklar lyd» kan du velge en lydfil som
  legges først og en som legges sist i eksporten (wav, flac, mp3, m4a, ogg eller aiff).
  Valget huskes til neste gang, og med «Podkastklar lyd» på får de samme lydstyrke som
  talen. Er en valgt fil borte når du eksporterer, starter ikke eksporten, og du får
  beskjed. Med «Ta med video» på legges ikke intro og outro til.
- **Varsel om død kanal i editoren.** Er en av kanalene i opptaket stille, sier
  redigeringen fra.
- **Redigeringen er enklere.** SundayRec leter ikke lenger etter prekenen. Du ser
  bølgeformen med to håndtak, flytter dem dit det du vil beholde begynner og slutter, og
  klipper bort resten. Ingenting læres av det du retter, og korreksjonene deles ikke.
- **Bare norsk og engelsk.** Svensk, dansk, tysk, fransk og polsk er fjernet. Har du
  valgt et av dem fra før, starter SundayRec på norsk hvis maskinen er norsk, ellers på
  engelsk.
- **Borte:** Diagnose med testopptak og målebenk, «Legg ut» på eksportkvitteringen,
  kirkeprofilen og kirkekalenderen, spesialopptak, eksport og import av
  innstillingsprofil, overføringen fra den gamle Electron-appen, bannerboksen om fjernede
  e-postvarsler, «Sjekk maskinen» i menylinjen og den avanserte mikseren og
  kanalreparasjonen. Gamle verdier i innstillingene leses og ignoreres uten feilmelding;
  et lagret filnavnmønster «church» leses som dato.
- **Personvernteksten sier bare det som faktisk samles inn:** krasj, kvalitetsdata om
  opptakene, funksjonstellere og planlagte opptak som ikke startet.
- **Under panseret:** seks kommandoer uten kaller, ubrukte tekster og én ubrukt
  avhengighet er fjernet, og dokumentasjonen er skrevet om til den nye kjernen.

## v0.30.1 — tryggere lange og planlagte opptak

- **Et langt lydopptak mister ikke lenger lyd når det bytter fil.** Når et opptak ble så
  langt at det ble delt i flere filer, stoppet lyden mens den forrige fila ble gjort
  ferdig. For mp3 kunne det være flere minutter. Nå fortsetter lyden rett over i neste
  fil, og den forrige gjøres ferdig i bakgrunnen. Opptak med video har fortsatt en kort
  pause ved filbytte.
- **Planlagte opptak starter tryggere.** Et planlagt opptak frigjør lydkortet på samme
  måte som når du trykker Start selv. Har ikke SundayRec tilgang til kameraet, blir det
  et lydopptak med et varsel, ikke et tapt opptak. Lyden venter ikke lenger på at
  kameraet skal bli klart.
- **Papirkurven tømmes ikke for tidlig** hvis klokka på maskinen blir stilt fram.
- **Opptaksmappa er ryddigere.** Arbeidsfila som lages mens et opptak gjøres ferdig, er
  skjult, og en video som reddes etter et krasj, får med seg den separate lydfila.
- **Stopp venter lenge nok** når flere deler av et langt opptak fortsatt gjøres ferdig.
- Småfeil i redigeringen er rettet: lytting, angre forbi 50 steg, piltastene, og raske
  åpne-og-lukke-trykk.
- Under panseret: programbibliotekene er oppdatert.

## v0.30.0 — redigering med tastaturet

- **Mellomrom spiller og pauser** i redigeringen, som i andre redigeringsprogrammer — også
  rett etter at du har klikket en knapp. Piltastene flytter spillehodet ett sekund (med Shift
  fem), Home og End går til start og slutt, og ⌘Z / Ctrl+Z angrer et kutt.
- **Prekenvinduet kan gjøres større igjen.** Etter «Behold bare prekenen» kunne håndtakene
  bare dra vinduet mindre.
- **Kutt går ikke lenger tapt.** Et kutt du la til mens en eksport gikk, ble regnet som lagret
  uten å være med i fila, og «Forkast endringer» lot de forkastede kuttene komme tilbake neste
  gang du åpnet opptaket.
- Et holdt piltrykk på et preken-håndtak er ett angre-steg, og fokuset blir ikke borte når
  knappen du sto på forsvinner.

## v0.29.1 — vedlikehold

- **Den gamle lydkoden er fjernet.** Lyden i redigeringen og eksporten har gått gjennom den
  nye lydmotoren siden v0.27; reservekoden fra før den er nå slettet. Du skal ikke merke noen
  forskjell.

## v0.29.0 — nytt utseende med mer luft og enklere ord

- **Start er alltid synlig.** Start-knappen, «Neste» i redigeringen og knappen i Eksport
  står i en fast linje nederst i vinduet. Før kunne Start havne under bunnlinja når
  «Lyd fra»-kortet var åpent. Feilmeldinger legger seg over linja, ikke oppå knappen.
- **Mer luft og roligere sider.** Større avstand mellom blokkene og inne i kortene, færre
  skriftstørrelser, og innholdet strekkes ikke ut over hele bredden på store skjermer.
  Måleren vises ikke lenger dobbelt på Opptak når «Lyd fra» er åpent.
- **Innstillingene er delt i sju seksjoner** med snarveier øverst: Kirke og språk,
  Tidsplan, Legg ut, Opptaket, Oppdateringer og personvern, Hjelp og feilsøking, og Om.
- **Biblioteket har én tydelig knapp per opptak.** «Rediger» er hovedknappen, mens «Vis i
  Finder» (på Windows «Vis i Utforsker») og «Slett» er dempet.
- **Vanlige ord i stedet for fagord.** «Redigering» heter «Bibliotek», «Eksportering»
  heter «Eksport», mikseren heter «Lydjustering», «Forhåndsbuffer» heter «Ta med lyd fra
  før Start», «Diagnose» heter «Sjekk maskinen», og «Innstillingsprofil» heter «Flytt
  oppsettet til en annen maskin». Hver bryter i lydjusteringen har et hverdagsord, med
  fagordet (for eksempel kompressor) i en linje under. Gjelder alle sju språk.

## v0.28.0 — ny avspilling i redigeringen og varsel om dempet mikser

- **Kuttene i den eksporterte fila høres ut som i Klipp.** Før hadde fila en kort dukk mot
  stillhet (15 ms) ved hvert kutt, mens Klipp spilte en myk overgang (20 ms). Nå leser
  eksporten lyden gjennom samme program som avspillingen, så overgangen er den samme, og fila
  er like lang som delene du beholder. For video der bildet kopieres, skifter lyden på samme
  sted som bildet. Eksporttiden er den samme som før: en 90 minutters mp3 med tre kutt tok
  43–47 s før og 42–46 s etter på en Mac (M1 Pro), og med «Tale»-profilen 195 s før og 191 s
  etter. Må prøves ved å lytte over et kutt i en holdt tone i Klipp og i fila.
- **Et opptak som starter stopper lyttingen i redigeringen.** Hvis du hadde Lyd- eller
  Klipp-steget åpent og spilte av, gikk avspillingen videre ved siden av opptaket, og
  lydkortet var opptatt. Nå stopper lyttingen når opptaket starter, også for et planlagt
  opptak mens vinduet er skjult. Redigeringen sier fra, og neste «spill» begynner på nytt.
- **Videoopptak med en ødelagt videofil blir levert med lyd.** Før stoppet en videofil
  som ikke lot seg lese hele leveringen, og du satt igjen med en rå lydfil. Nå lages
  mp4-en med lyd, du får en melding om at bildet er ufullstendig, og videofila ligger
  igjen ved siden av opptaket i stedet for å bli slettet.
- **Video uten lyd etter en krasj blir liggende der du finner den.** Hvis lydfila var
  borte etter en avbrutt økt, lå videofila skjult i opptaksmappa for alltid og tok
  flere GB. Nå flyttes den til opptaksmappen din og vises i historikken.
- **Krasj rett etter levering gir ikke lenger et dobbelt opptak.** Hvis appen
  avsluttet mellom at mp4-en var ferdig og at lydfila ble ryddet bort, laget neste
  oppstart en ekstra mp4 med bare lyd og en ekstra rad i historikken. Nå gjenkjennes
  opptaket som allerede levert.

- **Avspillingen i steget Klipp går på samme motor som Lyd.** Opptaket spilles ikke
  lenger av et lydelement i vinduet, og det lages ingen mellomfil for formater vinduet
  ikke kunne spille: motoren leser alle formater selv. Kuttene er en del av det som
  spilles (20 ms krysstoning i stedet for at lyden dempes og hopper), spillehodet
  følger lydkortet, og et hopp i bølgeformen høres etter 70–120 ms på en Mac (M1 Pro, en
  90 minutters mp3; før 95–160 ms). Legger du til, fjerner eller angrer et kutt mens det
  spiller, fortsetter lyden fra samme sted med det nye programmet, med et lite opphold og
  uten klikk. På Macen ga 17 sekunder med hopp, pause og nye kutt `underruns 0 xruns 0`.
  Må prøves ved å lytte etter klikk og hakk, og at spillehodet holder seg i takt gjennom
  en hel gudstjeneste, på Mac og Windows (RIG-DAY).

- **«Før» og «Etter» i steget Lyd er et bytte, ikke en ventetid.** Lyttingen spilles
  nå av avspillingsmotoren i stedet for en tjue sekunders mp3 som ble laget for hvert
  valg: ingen fil lages, og både originalen og lyden gjennom profilen ligger klare.
  Å trykke «Før» eller «Etter» er hørt innen 20 ms, også mens det spiller, og
  lyttingen stopper ikke etter tjue sekunder: den fortsetter fra midten av prekenen
  til du trykker pause eller forlater steget. Bytter du profil eller mikserinnstilling
  mens det spiller, krysstoner motoren over til den nye lyden uten pause, og den nye
  høres etter høyst et halvt sekund (første gang for et valg tar det lengre, fordi
  nivået for hele opptaket måles først, som før). På en Mac (M1 Pro, en 90 minutters
  mp3) ga 13–17 sekunder med ti–femten bytter av side og profil `underruns 0
xruns 0`, og en ny kjede var klar til å krysstones inn etter 75 ms. Må prøves ved
  å lytte etter klikk, ekko og pumping når du bytter mens det spiller (RIG-DAY).

- **På Mac sier «Hvem får beskjed?» nå om varsler faktisk er slått på for SundayRec.**
  Før sto det «vet ikke» og en knapp for testvarsel. Nå leser appen systemets
  varselinnstilling og viser grønt når varsler er på, og rødt når de er av for
  SundayRec (eller bannerstilen er satt til «Ingen»). Er innstillingen aldri
  spurt om, eller svaret uteblir, står det «vet ikke». Første gang du trykker
  «Send testvarsel» på en Mac der SundayRec aldri har spurt, ber appen macOS om
  tillatelse (du får macOS' vanlige spørsmål), og kortet oppdateres med svaret
  før testvarselet sendes. Appen spør bare da, aldri ved oppstart, og ikke igjen
  etter at du har svart. Må prøves på en ekte Mac med varsler av og på.

- **Dempet mikser oppdages mens opptaket går.** Opptaksvinduet viser nå lydstyrken
  (kortsiktig LUFS, over de siste 3 sekundene) under toppmåleren, og Bibliotek viser
  den integrerte lydstyrken for hvert nye opptak. Har lydstyrken vært under
  −40 LUFS i mer enn 5 minutter, sier appen fra: «Opptaket er svært svakt — er
  mikseren dempet?», som banner og som systemvarsel når vinduet ikke er i fokus, én
  gang per opptak. Et kort stille parti (bønn, stillhet) utløser det ikke, og er stillhetsvarselet allerede gitt, kommer ikke dette i tillegg. Måleren
  kjører på skrivertråden, ikke i lydtilbakekallet: på en 8-kanalers strøm ved
  10 ganger sanntid ble ingen lydprøver tapt og ringbufferen ble aldri mer enn
  noen tiendedels sekund full, med og uten måler. Må prøves med en dempet mikser
  på flerkanalskortet; −40 er ikke målt mot ekte opptak ennå.

- **«Behold bare prekenen» på en video går flere ganger raskere.** Når videoen bare
  kuttes (ingen annen bildebehandling), kopieres bildet rett fra opptaket i stedet for
  å kodes om, og lyden lages over nøyaktig de samme stykkene. Lyd og bilde følger
  hverandre ved hvert kutt (målt med klapp og blink: innenfor ett bilde). En preken på
  30 minutter fra en 90 minutters video tok 20 sekunder i stedet for 83 (51 i stedet for
  121 med «Tale») på testmaskinen. Prisen: et
  kopiert stykke kan bare begynne på et nøkkelbilde, så starten kan ligge opptil
  2 sekunder tidligere enn du satte den (aldri senere, så ingen ord forsvinner). Eldre
  opptak med få nøkkelbilder, og kutt kortere enn to sekunder, eksporteres som før:
  langsomt, men nøyaktig.

- **Analysen av et langt opptak er over tre ganger så rask.** Før ble fila lest fire
  ganger fra du åpnet den til alt var analysert: for bølgeformen, for å finne
  prekenen, for å sjekke kanalene og for «Tale»s analyse. Nå leses den én gang,
  og alle fire får det de trenger fra den ene lesingen. På en 90 minutter lang
  mp3 gikk tiden fra åpning til ferdig analyse fra 36 til 10 sekunder; bølgeformen
  kommer like raskt som før (5,6 sekunder). Resultatene er de samme: samme
  prekenforslag, samme kanaldiagnose, samme «Tale»-vedtak. Støygulvet som velger
  «støyfylt rom»-kjeden regnes nå ut av appen selv, eksakt etter definisjonen
  (minste glidende 50 ms-topp), i stedet for av ffmpegs `astats`, som i sjeldne
  tilfeller leser opptil to desibel for lavt. Må prøves på en ekte Windows-PC
  (tråder og 44,1 kHz-filer).

- **Det gamle `astats`-målet er borte, og «én lesing» er nå bevist.** Å åpne et opptak
  leser fila én gang, også et på 90 minutter, og det er en teller i testene som
  sier det, ikke en antakelse. Eksporten og forhåndslyttingen måler fortsatt
  lyden etter klipp og kjede i en egen lesing hver, og telleren viser dem som det.
  Ingenting endrer seg for deg i bruk; den gamle målekoden er ryddet bort.

## v0.27.0-beta.1 — ny lyd i redigeringen og ny videomotor, til beta-ringen

- **Videoen på Windows ligger ikke lenger etter lyden.** Kamerabildene ble stemplet med tiden de kom fram til appen, ikke tiden de ble tatt – på et USB-kamera 50–150 ms senere, så bildet kunne ligge 1–4 bilder bak lyden. Nå brukes kameraets egen fangsttid (som på Mac). Må prøves på en ekte Windows-PC (klappetest).

- **Maskinvarekoderen for video faller nå trygt tilbake, og et opptak uten bilde
  sier fra.** Feilet skjermkortets videokoder (VideoToolbox, NVENC, Media
  Foundation) rett etter start, ble det før en video uten bilde, og samme valg ble
  gjentatt ved hvert opptak. Nå tar programvarekoderen over fra første bilde, og
  valget prøves ikke igjen. Står bildet stille midt i et opptak (koderen døde), eller
  åpnet kameraet aldri, står det i opptaksvinduet: «Bildet stoppet — lyden tas
  fortsatt opp» eller «Kameraet åpnet ikke — lyden tas opp, men uten bilde». Lyden
  berøres ikke. Teksten finnes på alle sju språk.

- **Kameraet som er stumt regnes som borte, og forhåndsvisningen står ikke død etter
  Stopp.** Et kamera som er koblet til men ikke sender bilde (en HDMI-kilde som er
  slått av, en iPhone som er låst) ga før en melding som blinket av og på, og
  60-sekundersvarselet kom aldri; nå står meldingen fast, og varselet kommer etter
  ett minutt. Starter et nytt opptaksfragment mens kameraet er borte, kobler det seg
  til igjen når kameraet er tilbake, og viser at kameraet er borte i mellomtiden
  (før sa appen at alt var i orden). Etter Stopp uten at noen så på kamerabildet,
  viser kamerasiden igjen bilde neste gang, og åpner du kamerasiden akkurat når
  opptaket starter, brukes det samme kameraet i stedet for to.

- **Mikserens støyfjerning skåner nå musikken.** «Støyfjerning» i den avanserte
  mikseren er blitt like varsom som i «Tale»: den virker på tale og på rommets
  stillhet i pausene, men lar en holdt akkord eller en pad stå urørt (før kunne den
  ta ned slike toner med nesten hele innstillingen, ca. 10 dB). Støyen i pausene
  fjernes som før.

- **«Etter» er som regel klar når du trykker.** Appen begynner å måle hele
  programmet så snart du åpner Rediger → Lyd, og måler på nytt et øyeblikk etter at
  du endrer valget, mikseren eller kuttene. Første «Etter» trenger derfor som
  regel ikke vente. Er målingen ikke ferdig, står det «Gjør klar lytting – første
  gang tar det litt tid …» (på alle sju språk). Appen starter ikke målingen mens
  det tas opp, og avbryter den hvis et opptak eller en eksport begynner.

- **Du får vite at kameraet er borte, og at lyden går videre.** Faller kameraet
  ut under et opptak, står det «Kameraet falt ut — lyden tas fortsatt opp» i
  opptaksvinduet så lenge kameraet er borte, og meldingen forsvinner av seg selv
  når bildet er tilbake. Er kameraet borte i over ett minutt og du ikke ser på
  appen, kommer det i tillegg et varsel på maskinen, én gang per utfall. Teksten
  finnes på alle sju språk.

- **Forhåndslyttingen spiller det eksporten lager.** «Etter» i Rediger → Lyd er nå
  bygget av nøyaktig de samme valgene som eksporten: er den avanserte mikseren på,
  hører du mikserens lyd (ikke «Tale»), et opptak med en død kanal spilles reparert
  på begge ører, og de tjue sekundene får det nivået hele prekenen får, ikke et
  nivå som passer akkurat de sekundene. Første gang du trykker «Etter» måler appen
  hele programmet (omtrent ett minutt for 45 minutter lyd); deretter går det raskt.

- **«Tale» tar ikke lenger brum for bakgrunnsstøy, og støyfjerningen pumper ikke
  i lange pauser.** Støyfjerningen leser nå selv hvor stille rommet er, i selve
  lyden den renser. Før kunne et opptak med brum få svake holdte toner, som en
  pad under bønn, dempet med 9 dB, og et opptak som var startet lenge før
  gudstjenesten (eller hadde en død kanal) kunne få støyen til å hoppe opp og ned
  i hver lang pause. Et opptak med sterk brum får nå også støyfjerning.

- **Faller kameraet ut under opptaket, kommer bildet tilbake av seg selv.**
  Trekkes USB-kabelen til kameraet, eller en iPhone som brukes som kamera går
  utenfor rekkevidde, fortsetter opptaket som før og lyden merker ingenting.
  Bildet står stille i to sekunder og blir så svart. Når akkurat det samme
  kameraet er tilbake, tas det i bruk igjen etter noen sekunder, uten at du
  trenger å gjøre noe og uten at opptaket deles. Et annet kamera som settes i
  samme port blir ikke tatt for det som falt ut.

- **Lyd-steget sier hva som ble gjort.** Står profilen på «Tale», viser Rediger →
  Lyd nå i korte setninger hva appen fant og tok bort i akkurat dette opptaket:
  «Vi fjernet brum fra strømnettet», «Vi dempet bakgrunnsstøyen», «Vi dempet
  ekkoet i rommet» eller «Vi fjernet klikk og knitring». Var opptaket rent,
  står det «Opptaket var rent.». Teksten finnes på alle sju språk.

- **«Tale» renser av seg selv.** Profilen «Tale — tydelig» hører nå på
  opptaket før den behandler det, og tar bare med det som trengs: brum fra
  strømnettet (50 eller 60 Hz, velges automatisk), jevn bakgrunnsstøy, en lang
  etterklang i et stort rom, og knitring eller klikk. Et rent opptak slipper
  gjennom uten rensing. Det er ingen nye knapper. Støy- og romklangfjerningen
  virker bare mens noen snakker eller det er stille i rommet, så orgel, holdte
  akkorder og akkompagnement dempes ikke (en holdt akkord kom gjennom med 0,0 dB
  endring, mot 9 dB med vanlig støyfjerning). Merk at lyd med mye rytme og
  stemmelignende variasjon, som trommer, kan få litt støyfjerning; «Tale og
  musikk» bruker ikke denne rensingen.

- **Kamerabildet blinker ikke lenger ved start og stopp.** Bildet kommer nå
  fra samme kameraøkt som opptaket, både på Opptak og i opptaksvinduet, så det
  står uavbrutt når du trykker Start, mens opptaket går, når du stopper og
  ved delingen av lange opptak. Før måtte appen slippe kameraet ved Start og
  vente rundt tre sekunder etter Stopp før bildet kom tilbake. Det som vises er
  det som tas opp: samme kamera, og speilvending vises likt i bildet og i fila.

- **Opptaksvinduet sier fra hvis kameraet ikke henger med.** Klarer ikke
  maskinen å kode alle bildene, hopper appen over noen få og viser en rolig
  merknad: «Kameraet henger litt etter, så noen bilder er hoppet over. Lyden er
  ikke berørt.» Lyden påvirkes aldri. Hvis du har slått på anonym
  kvalitetsrapportering, telles antall hoppede bilder (bare tallet, ingen
  kameranavn) slik at vi kan se om det skjer på ekte maskiner.

- **Lydbehandlingen i redigeringen gjøres nå av appen selv.** Høypass, EQ,
  kompressor og resten av kjeden (både «Tale»-profilene og mikseren) kjøres i
  appen, og ffmpeg dekoder, klipper og koder bare. Mikseren og eksporten bruker
  nøyaktig samme kjede, så det du hører er det du får. Innstillingene er stilt
  inn på nytt fordi filtrene ikke er identiske: kompressoren jevner lydstyrken
  like mye som før, romklangfjerningen lar holdte toner være, og støyfjerning
  tar nå faktisk bort støy (tidligere nesten ingenting). Støyfjerningen er
  begrenset til 12 dB, og glideren «Støygulv» i mikseren er borte fordi den nye
  støyfjerneren finner gulvet selv. Merk at støyfjerning også demper toner som
  holdes lenger enn ca. 1,5 sekunder.

- **Eksport med mastring er mer enn dobbelt så rask, og treffer nivået.** Nivået
  settes nå av appen selv i stedet for av ffmpegs `loudnorm`: lyden måles etter
  at klippene og lydkjeden er lagt på, og får én jevn forsterkning til
  presetets mål (for eksempel −16 LUFS for «Tale — tydelig»). Bare de sjeldne
  toppene tas av en begrenser, så lyden komprimeres ikke. En eksport av en
  gudstjeneste på 90 minutter gikk fra 3 minutter og 42 sekunder til 1 minutt
  og 36 sekunder på vår testmaskin, og landet på −16,0 LUFS i stedet for
  −21,9. Kvitteringen viser nivået fila faktisk fikk. Eksporten bruker
  midlertidig ca. 2 GB ledig plass på systemdisken for 90 minutter, og sier fra
  før den starter hvis det ikke er plass.
- **Forhåndslytting og nivåmåling i «Lyd» bruker samme nivåsteg som eksporten**,
  så det du hører og måler før du eksporterer er det eksporten starter fra.
- **Videoopptak går nå alltid gjennom appens egen opptaksmotor.** Lyden i et
  videoopptak tas opp på samme måte som et rent lydopptak, og appen leser
  kameraet selv ved siden av. Bildet følger lyden: faller kameraet ut, blir
  bildet stående eller svart, men lyden tas opp uten hull. Den gamle veien
  gjennom ffmpeg er borte.
- **Valget «Opptaksmotor» under Avansert er borte**, også på Windows. Det
  finnes bare én motor nå, så det er ingenting å velge. Hadde du valgt
  «Klassisk (DirectShow)», brukes den nye motoren uten at du trenger å gjøre
  noe.
- **Kamerakortet sier nå hva kameraet leverer også på Windows** (for eksempel
  «maks 1080p · 30 bilder i sekundet»). Kameralista, systemsjekken før opptak og
  Diagnose bruker de samme listene som opptaket, så de sier ikke lenger at en
  enhet mangler når opptaket faktisk finner den.

## v0.26.0-beta.1 — én lydmotor, tydeligere feilmeldinger, til beta-ringen

Første del av ombyggingen. Alle lydopptak går nå gjennom appens egen lydmotor,
og appen sier fra hvorfor et opptak ikke startet. Kommer først til beta-ringen,
fordi selve opptaket er bygd om innvendig: det skal bevises på en ekte søndag
før stabil.

- **Live nivåmåler i ffmpeg-opptak på Windows avviste hele opptaket.** Filteret
  som sender nivåene til måleren hadde feil tegnbeskyttelse for Windows, så
  ffmpeg ga opp med «No option name near '2'» før ett eneste lydsegment var
  tatt opp. Rettet; filteret er nå testet mot ekte ffmpeg på Windows.

- **Appen sier nå fra hvorfor opptaket ikke startet.** Står ikke mikseren i,
  fikk du bare «Noe gikk galt»; nå står det at lydenheten ikke ble funnet. Det
  samme gjelder når mikrofonen er slått av i Windows eller brukes av et annet
  program. Mister appen tilgangen til mikrofonen midt i et opptak, avslutter
  den med beskjed om det i stedet for å prøve å koble til på nytt i timevis.
  Et rent lydopptak venter heller ikke lenger på en enhetsliste det ikke bruker,
  så en henger i den ikke lenger kan hindre en planlagt gudstjeneste i å starte.

- **«Test mikrofon» tester nå de samme kanalene som opptaket.** Testen tar opp
  på samme måte som et ekte opptak, med de kanalene og den samplingsfrekvensen
  du har valgt. Har du valgt kanal 4 og 5 på en digital mikser, måler testen
  dem i stedet for kanal 1 og 2, så «signalet er bra» betyr at det du faktisk
  tar opp har lyd. Mikrofoner som bare finnes som ASIO-enhet på Windows, blir
  heller ikke lenger meldt som «fant ikke enheten» i testen når opptaket
  fungerer fint.

- **Grunnlaget for appens egen kamerafangst på Mac.** Appen kan nå snakke
  direkte med kameraet gjennom macOS (AVFoundation) i stedet for via ffmpeg,
  og kjenner igjen en iPhone brukt som webkamera (Continuity). Ingenting
  endrer seg i opptakene ennå: den nye fangsten tas i bruk i en senere
  versjon, når bildene låses til lydens klokke.

- **Videoopptak får et nøkkelbilde hvert 2. sekund.** Et krasj midt i en
  gudstjeneste koster dermed høyst et par sekunder bilde, og søking i
  redigeringen går raskere. Gjelder alle videoopptak, uansett om maskinen koder
  med skjermkortet eller i programvare. Det legger også grunnlaget for at
  «Behold bare prekenen» senere kan gå på sekunder i stedet for minutter.

- **Videoopptak på Windows bruker skjermkortet til å kode.** Tidligere ble
  1080p kodet i programvare på Windows, og på en eldre PC ga det høy
  CPU-last, tapte bilder og hakking. Nå prøver appen
  NVIDIA, Intel, AMD og Media Foundation i den rekkefølgen, og husker den
  første som virker på akkurat denne maskinen. Prøven kjøres i bakgrunnen
  et minutt etter at appen er startet, aldri når et opptak starter, så et
  planlagt opptak aldri venter på den. Det første opptaket på en ny
  maskin kodes derfor i programvare, og de neste bruker skjermkortet.
  Finnes ingen, brukes programvare som før. Feiler den valgte koderen midt i et opptak, bytter
  appen til programvare og glemmer valget. Diagnosen viser hvilken koder som
  er i bruk.

- **Windows kobler til mikseren igjen med en gang den settes inn.** Når et
  opptak har mistet lydenheten, ventet appen på Windows ut en pause på opptil
  ti sekunder mellom hvert nytt forsøk, selv om mikseren allerede var tilbake.
  Nå sier Windows fra når en lydenhet dukker opp, og appen prøver med en gang —
  slik den allerede gjorde på Mac.

- **Den gamle ffmpeg-bufferen for forhåndsopptak er fjernet.** Forhåndsopptaket
  har brukt appens egen lydmotor siden august; den skjulte nødbryteren tilbake
  til ffmpeg er borte. Gamle innstillinger leses som før, og rester av
  forhåndsopptak etter et krasj ryddes fortsatt bort ved oppstart.
- **Lydopptak bruker bare appens egen lydmotor.** Den skjulte nødbryteren som
  sendte et lydopptak tilbake til ffmpeg er fjernet, og det er den automatiske
  reserveveien også: starter lydmotoren ikke, får du beskjed om det i stedet for
  at appen stille prøver en eldre vei. Gamle innstillinger leses som før.
  Valget «Klassisk (ffmpeg)» under Avansert er borte; på Windows står
  DirectShow-valget igjen for videoopptak.
- **Hakk i lyden telles nå av lydsystemet selv.** Opptaket teller hvert hakk
  macOS og Windows melder om, i stedet for å tolke tekst fra en loggfil. Tallet
  vises i diagnoserapporten, i lydtesten og i den anonyme helsestatistikken
  (bare et tall, ingenting om enheten).
- **Opptaket skiller bedre mellom feil på lydenheten.** En frakoblet mikser og
  et bytte av samplingsfrekvens gir fortsatt en gjenkobling, men en enhet som
  er opptatt av et annet program prøves på nytt med riktig beskjed, en nektet
  mikrofontilgang stopper opptaket med beskjed om hva du må gjøre, og et
  enkelt hakk eller en omruting av lyden avbryter ikke opptaket. Bytter
  du frekvens på Mac midt i opptaket, setter appen den ikke tilbake, men
  fortsetter i en ny fil.

- **Lisenser står nå i appen.** Under Avansert finnes et nytt kort, «Lisenser»,
  som viser programvaren fra andre som SundayRec er bygget på. Det forteller
  også at ffmpeg er GPL-lisensiert og hvor kildekoden finnes. Den samme lista
  følger med i installasjonsfilene.
- **Dokumentene sier nå riktig ffmpeg-versjon.** Appen har fulgt med ffmpeg 9.0.1
  siden v0.21.0, men veiledningene sa fortsatt 8.1.2. Lydnormaliseringen er
  målt på nytt mot 9.0.1 og oppfører seg som før.

## v0.25.3 — tryggere opptak og mange mindre rettelser

- **Opptaket overlever strømbrudd og krasj bedre.** Lyden lagres helt ned på
  disken hvert 5. sekund, leveringen er trygt lagret før kildefilene slettes, og
  et krasj midt i gudstjenesten gjenopprettes med forhåndsopptaket intakt.
- **Planlagt stopp stopper også et opptak som ble startet for hånd** rett før
  gudstjenesten, og «+15 min» virker for planlagte opptak. Testopptak og
  kamerasjekk avvises mens et opptak bruker mikrofonen.
- **Du får beskjed når appen bruker en annen mikrofon enn den lagrede**, og en
  mikser som kommer sent tilbake avslutter ikke lenger opptaket.
- **Papirkurven og Biblioteket peker alltid på riktig opptak**, også når to
  opptak har samme navn eller ble tatt opp samme sekund.
- **Personvern:** valget om automatisk oppdatering håndheves i appen, «Slett mine
  data» gis ikke opp ved en serverfeil, og mappenavn med mellomrom vaskes ut av
  krasjrapporter.
- **Editoren:** eksporten dør ikke på treg maskin eller ved stille opptak, og en
  mono-jingle gjør ikke hele eksporten mono.

## v0.25.2 — ingen tapte eller overskrevne søndagsopptak

- **To planlagte opptak rett etter hverandre blir begge tatt opp.** Planleggeren
  fyrte bare den første hendelsen på et tidspunkt, så når ett opptak sluttet idet
  det neste startet, ble det neste aldri startet. Den sovner heller ikke lenger
  for godt når planen leses som tom, og en importert profil vekker den.
- **Et opptak kan ikke lenger overskrive et annet.** Delte opptak får navn som
  ikke kan kollidere (`_part2`), leveringen skriver aldri over en fil som finnes,
  og Start avvises mens et opptak fortsatt lagres.
- **Innstillingene nullstilles ikke lenger.** Én ukjent verdi faller tilbake for
  det ene feltet, ikke for alle, og feiler lesingen ved oppstart, lagres ingenting
  over basen før den er lest.
- **Appen sier ikke «klar» mens opptaket fortsatt lagres**, Windows holder
  maskinen våken under videoopptak, og gjenkobling etter et utfall bytter ikke til
  en annen mikrofon.

## v0.25.1 — raskere videoeksport på Mac, Windows-data i den lokale appmappen

- **Eksport av video på Mac går omtrent 2,8 ganger raskere, uten målbart
  kvalitetstap.** Redigeringen ba maskinvareenkoderen om sanntid også når den
  eksporterte en ferdig fil, og da venter den på klokka i stedet for å gå så
  fort den kan. Det flagget er nå tatt bort fra eksporten. Målt på 20 sekunder
  1080p H.264: 3,4 sekunder mot 9,4 sekunder, med samme bildekvalitet (PSNR).
  Opptaket er uendret: det ber om sanntid, som det har gjort siden v0.25.0.
- **På Windows ligger historikken og innstillingene nå i Local AppData i stedet
  for Roaming.** Første gang du starter etter oppdateringen flyttes de
  automatisk og kontrollert, og et opptak som krasjet like før oppdateringen
  gjenopprettes som vanlig. Går flyttingen ikke, bruker appen den gamle
  plasseringen denne gangen og sier fra én gang. Mac er uendret.
- **Du kan gå tilbake til en eldre versjon uten at appen slutter å starte.**
  Fra denne versjonen åpner SundayRec også en database som en nyere versjon
  har oppdatert, i stedet for å stoppe før vinduet vises. Det gjelder
  nedgradering til denne versjonen eller nyere.
- **På Windows er `-setup.exe` den du laster ned, og den ber ikke om
  administratorpassord.** Den installerer for brukeren som kjører den, så en
  frivillig på en låst kirke-PC blir ikke stående fast. `.msi`-filen ligger
  fortsatt ved utgivelsen, men bare så en installasjon som allerede kom fra den
  kan oppdatere seg som før. Har du installert med `.msi` fra før, la appen
  oppdatere seg selv – den fortsetter på samme måte.
- **Windows-installasjonen har med WebView2-installereren selv.** Den trenger
  ikke lastes ned først, men trenger fortsatt nett for å hente selve
  WebView2-komponenten på en maskin som mangler den.

## v0.25.0 — eget lydkort for spesialopptak, og filene du velger velges i appens eget vindu

- **Overføringen av innstillinger fra en gammel installasjon skjer nå bare én
  gang, og appen holder selv tellingen.** Oppgraderer du fra den gamle appen,
  tas opptaksmappen og resten med som før. Men nettvisningen kan ikke lenger be
  om overføringen på nytt for å flytte opptaksmappen, og en mappe som ikke finnes,
  ikke kan skrives til, eller er appens egen datamappe, blir ikke opptaksmappe.
  Står en slik mappe i de gamle innstillingene, beholdes mappen du har, og resten
  tas med. Et sikkerhetstiltak.
- **Nettvisningen kan ikke lenger be oppdateringsmodulen om å hente en eldre
  versjon.** Oppdateringer virker som før — «Se etter oppdateringer nå» og
  installasjonen går gjennom appen selv — men tillatelsen nettvisningen hadde til
  å styre modulen er fjernet. Et sikkerhetstiltak.
- **Kvittering etter opptaket: «Rediger» og «Vis i Finder» virker også når
  historikken er treg, og er av med en forklaring når opptaket ikke fikk noen
  rad.** Opptaket sier selv hvilken rad det har, i stedet for at siden leter
  etter den på filstien.
- **En fil du slipper på vinduet åpnes bare hvis den er lyd eller video.** En
  tekstfil, et skript eller en nøkkelfil som slippes der, åpnes ikke og blir ikke
  gjort lesbar for siden. Et sikkerhetstiltak.
- **Gjenoppretting etter krasj leser bare det opptakeren selv har skrevet.**
  Et opptak som ble avbrutt gjenopprettes som før. Men en fil i
  gjenopprettingsmappen som ikke er skrevet av opptakeren — eller som peker på
  en beskyttet fil — gir ingen rad og sletter ingenting. Appen sier fra én
  gang og gir fila nytt navn med `.refused` på slutten; den slettes aldri, og
  den demper heller ikke varselet «opptak ble ikke tatt».
- **«Velg mappe …» for opptaksmappen åpnes nå av appen selv.** Vinduet ser ut
  som før, og du kan fortsatt lage en ny mappe i det — men bare en mappe du
  faktisk har valgt der kan bli opptaksmappe, og innstillingene kan ikke lenger
  få en annen mappe fra noe annet enn det vinduet. Et sikkerhetstiltak. Sier
  appen nei til mappen (en app, hjemmemappen, roten av disken), står mappen du
  hadde, og meldingen sier hvorfor, som før.
- **«Vis i Finder», papirkurven og det redigereren husker om et opptak
  navngir opptaket, ikke en filsti.** Det ser ut og virker som før: «Vis i
  Finder» på en rad, på «Siste opptak», på kvitteringen etter opptaket og på
  eksportkvitteringen; «Slett» med «Angre»; og tittelen, kutt-utkastet og
  prekenvalget som blir liggende ved opptaket til neste gang du åpner det. Men
  appen finner nå selv fila til opptaket du mener — fra historikken eller fra
  eksporten du nettopp laget — og tar ikke imot noen sti utenfra. Et
  sikkerhetstiltak. Er fila borte, sier knappen det som før.
- **«Åpne fil …» og slipp av en fil åpnes nå av appen selv.** Vinduet ser ut
  som før, og et opptak åpnes som før — fra Opptak, Bibliotek, «Sist redigert»,
  «Åpne fil …» eller ved å slippe en fil på vinduet. Men bare en fil du faktisk
  har valgt, eller et opptak appen selv har i historikken, kan redigeres og
  eksporteres — et sikkerhetstiltak. Er fila borte (flyttet til papirkurven, en
  disk som er tatt ut), sier appen «Fant ikke fila» der den før ga en generell
  feil. Eksporter du et opptak som ikke lenger er åpent, ber appen deg åpne det
  på nytt.
- **Intro og outro til eksporten følger det som er lagret.** Klippene velges i
  et vindu appen åpner selv og lagres i innstillingene; eksporten ber bare om
  «med intro» og «med outro». Innstillingene dine kan ikke lenger få et klipp
  fra noe annet enn det vinduet — og et klipp som er borte stopper eksporten
  med en forklaring i stedet for å gi en kortere fil i det stille.
- **Eksport og import av innstillinger åpner lagre- og åpne-vinduet fra appen
  selv.** Det ser ut som før, men nå er det bare fila du velger i vinduet som
  blir skrevet eller lest — et sikkerhetstiltak. Ved import spør appen nå om
  du vil erstatte innstillingene før vinduet åpnes, ikke etter at du har valgt
  fila.
- **En feil valgt fil nullstiller ikke lenger innstillingene.** Velger du noe
  som ikke er en innstillingsprofil, sier appen fra og endrer ingenting. Før
  ble alt satt tilbake til standard — også opptaksmappen og tidsplanen. Og en
  profil tømmer aldri tidsplanen på maskinen du importerer til.
- **En innstillingsprofil rører ikke maskinens eget oppsett.** Lydenheten og
  kanalene, kameraet, opptaksmappen og «Start automatisk med maskinen» blir
  som de er på maskinen du importerer til — de er ikke lenger med i profilen.
  Det samme gjelder lydkortet et spesialopptak har valgt selv: det følger
  ikke med profilen. En import slår heller aldri på automatisk sletting av
  opptak eller gjør tiden kortere, og et tomt kirkenavn eller en tom
  ansvarlig person i profilen tømmer ikke det som står på maskinen. Før kunne
  en profil fra en maskin som aldri var satt opp, få kirke-PC-en til å ta opp
  fra feil lydenhet og ikke starte etter en omstart.
- **«Velg mappe …» på Eksportering åpnes nå av appen selv.** Vinduet ser ut
  som før, men bare en mappe du faktisk har valgt i det kan få eksporten — et
  sikkerhetstiltak. Er mappen borte når du trykker Eksporter (en minnepinne
  som er tatt ut), sier appen det og ber deg velge på nytt, i stedet for en
  generell feilmelding.
- **Forhåndssjekken på Opptak-siden sier hvilket lydkort som mangler.** Når et
  spesialopptak skal ta opp fra sitt eget lydkort og det ikke er koblet til,
  navngir raden nå lydkortet («Lydenheten «Zoom H6» for spesialopptaket er ikke
  tilkoblet …») — som varselet allerede gjorde — i stedet for å peke på
  lydenheten i innstillingene. Faste ukentlige opptak sier det samme som før.
- **Strømbrudd midt i en eksport etterlater ikke lenger en halvferdig fil.**
  Før kunne den bli liggende for godt hvis du hadde valgt en egen mappe for
  eksporten, eller hvis opptaket du redigerte var åpnet fra utenfor
  biblioteket. Nå noterer SundayRec hvor eksporten skriver, og fjerner den
  halvferdige fila neste gang appen starter. Står den på en minnepinne som ikke
  er satt i da, ryddes den ved en senere oppstart når pinnen er på plass.
  Ferdige eksporter og opptak røres aldri, og heller ikke fila til en eksport
  som allerede er i gang.
- **Opptaksmappen må være en vanlig mappe.** Velger du en ny opptaksmappe,
  sier appen fra og forklarer hvorfor hvis den ikke kan brukes: en app, et
  prosjekt som Keynote eller Logic lagrer som en mappe, selve hjemmemappen
  eller roten av disken. Mappen du allerede tar opp i, beholdes som før. Og
  finnes ikke opptaksmappen ennå når du trykker «Åpne opptaksmappen», sier
  appen nettopp det.

## v0.25.0-beta.1 — eget lydkort for spesialopptak, til beta-ringen

Spesialopptak kan ta opp fra sitt eget lydkort, og «Åpne opptaksmappen» virker.
Kommer først til beta-ringen, fordi opptaksmotoren også er delt opp innvendig:
ingenting skal oppføre seg annerledes, men det skal bevises på en ekte søndag
før stabil.

- **«Åpne opptaksmappen» i menylinja åpner faktisk mappa.** Før gjorde den
  ingenting, uten å si fra. Nå åpner den opptaksmappa — også når du ikke har
  valgt noen (da er det «SundayRec» i Dokumenter) — og sier fra hvis mappa ikke
  finnes ennå. «Vis i Finder» går via appen og viser bare opptak og eksporter
  du har laget.
- **SundayRec bruker ikke lenger maskinens nøkkelring.** Appen lagrer ingen
  passord, og har ikke gjort det siden e-postvarslene ble fjernet. Oppgraderer
  du rett fra v0.22.0 eller eldre, kan et gammelt e-postpassord ligge igjen i
  nøkkelringen; ingenting leser det, og du kan slette det der om du vil
  (Nøkkelringtilgang → søk «sundayrec»).
- **Spesialopptak kan ha sitt eget lydkort.** Når du legger inn et
  spesialopptak (Avansert → «Flere tider og spesialopptak»), kan du velge en
  annen lydenhet enn den vanlige — for eksempel en USB-mikrofon til et
  bryllup. Er den ikke koblet til når opptaket starter, tas det opp fra den
  vanlige lydenheten i stedet, og du får et varsel om det. Faste ukentlige
  opptak tar opp akkurat som før.
- **Opptaksmotoren er delt opp innvendig.** Opptaksmotorens største fil er delt i
  mindre deler uten at noe er endret i hva den gjør. Merker du noe uvanlig med
  et opptak i denne betaen, si fra.

## v0.24.0 — varslene sier det tydeligere

Varslene sier hva som skjedde på ditt språk, og SundayRec-ikonet i menylinja
viser når et planlagt opptak ikke ble tatt.

- **Feil under opptak på ditt språk:** når et opptak stopper med feil, viser
  varselet på skjermen den samme setningen som appen selv — ikke en teknisk
  linje fra opptaksmotoren.
- **Tapt opptak:** varselet sier hva slags opptak det var og når, på appens
  språk (for eksempel «Weekly recording (11:00–13:00) (Sun 11:00)»). Du får
  fortsatt bare høre om hvert tapte opptak én gang, også om du bytter språk.
- **Menylinja sier fra:** når et planlagt opptak ikke ble tatt, blir
  SundayRec-ikonet i menylinja gult med linja «Planlagt opptak ble ikke tatt —
  klikk for detaljer», til neste opptak starter.
- **Vekkehistorikken fylles:** under Avansert → Test vekking vises nå planlagte
  opptak som ble gått glipp av mens «Vekk maskinen fra dvale» var på, med dag
  og dato.

## v0.23.0 — varslene på maskinen

Feil varsles på selve opptaksmaskinen, og nå kan du se at varslene faktisk
kommer fram. v0.22.0 ble aldri utgitt som egen versjon, så denne utgivelsen tar
også med «Innhold» og «Legg ut» i eksporten og at e-postvarslene er fjernet (se
v0.22.0 og v0.21.0 under).

- **Ser du varslene?** Varsel-siden viser om systemet slipper gjennom
  SundayRecs varsler, med knappene «Send testvarsel» og «Åpne innstillinger».
  På Windows blir kortet «Hvem får beskjed hvis noe går galt?» gult når varsler
  er slått av for SundayRec. På Mac kan ikke appen lese det ennå — der er
  testvarselet måten å sjekke på.
- **Under opptaket:** stillhet, manglende lyd, en lydkilde som faller ut og
  lite plass på disken gir nå også et varsel på skjermen når SundayRec-vinduet
  ikke er foran — én gang per opptak for hver type.
- **Ingen stille startfeil:** SundayRec sier nå fra når vekkingen før et
  planlagt opptak ikke kan settes opp, og når et forsinket opptak ikke kunne
  forberedes. Et planlagt opptak som ble gått glipp av meldes selv om maskinen
  har vært av i opptil en uke (før: ett døgn).
- **«Planlagt opptak avsluttet»** vises bare når noe faktisk ble tatt opp.

## v0.22.0 — «Innhold», «Legg ut» og e-postvarsler ut

Aldri utgitt som egen versjon — endringene kom ut med v0.23.0.

Prekenen ut på SoundCloud (eller YouTube, Spotify eller menighetens egen side)
med færre steg. Appen laster fortsatt ikke opp noe selv. v0.21.0 ble aldri
utgitt som egen versjon, så denne utgivelsen tar også med at e-postvarslene er
fjernet (se v0.21.0 under).

- **«Innhold» i eksporten.** Tittel, taler og beskrivelse skrives inn før
  eksporten og følger fila som tagger, sammen med menighetsnavnet og datoen.
  Med tittel heter fila `2026-09-27 Tittel.mp3`, som er det SoundCloud og
  lignende foreslår som tittel. Uten tittel heter den som før. Innholdet
  huskes ved opptaket til neste gang, og på en helligdag foreslås dagens navn.
- **«Legg ut» på kvitteringen.** Tittel og beskrivelse med hver sin
  «Kopier», og en knapp som åpner opplastingssiden i nettleseren.
- **Innstillinger → Avansert → Legg ut.** Velg kanal (SoundCloud er standard)
  og skriv en fast beskrivelse med `{tittel}`, `{taler}`, `{dato}` og `{kirke}`.
- **Anonym bruksstatistikk**, for dem som har slått den på, teller hvor ofte
  «Legg ut» brukes per kanal — aldri lenken eller teksten.

## v0.21.0 — e-postvarsler er ute

Aldri utgitt som egen versjon — endringene kom ut med v0.23.0.

Feil varsles nå på selve opptaksmaskinen, og ingen andre steder.

### E-postvarsler er fjernet

SundayRec sender ikke lenger e-post når noe går galt. Oppsettet — egen
e-postserver med app-passord, eller påmelding med bekreftelseslenke — var for
tungvint for en frivillig, og appen skal ikke sende noe ut av maskinen for å
melde en feil. Beskjeden kommer i stedet der noen faktisk kan gjøre noe med
den: som et varsel på selve opptaksmaskinen.

- **Feil varsles alltid på maskinen.** Et opptak som stopper med feil, et
  planlagt opptak som ikke kommer i gang og et planlagt opptak som aldri ble
  gjort gir et systemvarsel, og ingen innstilling slår det av. Bryteren «Varsel
  på maskinen» gjelder bare meldingene om at et planlagt opptak startet og
  stoppet, og teksten under den sier nå akkurat det.
- **«Hvem får beskjed hvis noe går galt?»** svarer «På maskinen» og er ikke
  lenger gul.
- **Borte:** e-postbryteren og adressefeltet med «Send en test», kortet
  «E-postserver (SMTP)» under Avansert, påmeldingen til SundaySuites
  e-posttjeneste og kvitteringen når et planlagt opptak var ferdig.
- **Ved oppdatering** rydder appen etter seg én gang: e-postinnstillingene
  fjernes, det lagrede e-postpassordet slettes fra maskinens nøkkelring (bare
  der en e-postserver var satt opp), og køen og påmeldingen til
  e-posttjenesten slettes fra databasen. Hadde du e-postvarsel slått på, viser
  Opptak-siden én gang «E-postvarsler er fjernet». Alle andre innstillinger
  beholdes.

## v0.20.0 — FFmpeg 9 og rammeverk-runden

Rammeverk-runden for desktop-appene (19.09). Motoren under opptak og eksport er
byttet, resten er vedlikehold du ikke ser.

- **FFmpeg 8.1.2 → 9.0.1.** Samme byggservere og samme to-lags pinning som før
  (arkivet mot utgiverens SHA-256, binæren mot `ffmpeg-checksums.json`). Alle
  seks binærpinnene er satt på forhånd, også Windows. Hele Rust-suiten er kjørt
  med ekte 9.0.1 og `SUNDAYREC_REQUIRE_SIDECAR=1`, så røyktestene for mastring,
  kanaldiagnose, MP3/FLAC/video-eksport, avbrudd og timeout har målt mot den nye
  versjonen og ikke hoppet over seg selv.
- **reqwest 0.12 → 0.13.** TLS går fortsatt på `ring`, som i oppdatereren, og
  sertifikatene sjekkes nå mot operativsystemets rotsertifikater. Underveis ble
  det funnet en panikk som ville rammet første nettkall: reqwest 0.13 bygger
  ingen klient uten en installert kryptoleverandør. `http_client()` installerer
  den nå, og en test vokter det.
- **TypeScript 7** via `@typescript/native` (se `docs/archive/TYPESCRIPT-7.md`).
- **Avhengigheter.** Nyeste minor/patch i npm og cargo, vitest 5.0.1. Rust 1.98.1
  i CI, og Tauri-pakkene bumpes nå i én Dependabot-PR på tvers av npm og cargo.

## v0.19.2 — sikkerhet, avhengigheter, og beta følger stabil

Sikkerhetsrettelse og opprydding i avhengighetene. Beta-ringen får nå samme
utgivelse som stabil.

- **Sikkerhet.** rustls 0.23.43 → 0.23.45 (RUSTSEC-2026-0285: TLS
  1.3-håndtrykksmeldinger godtatt på tvers av krypteringsnivå). rustls er
  TLS-stakken under oppdatereren, telemetrien og e-postvarslene. js-yaml 4.3.2
  (GHSA-2883-xcg3-v3hh) gjelder bare utviklerverktøy.
- **Avhengigheter.** getrandom 0.4, uuid 1.26.1 og tract-onnx 0.23.7; vitest 5;
  @preact/signals 2.11.2, vite 8.3, eslint 10.10, typescript-eslint 8.70,
  Playwright 1.63 med flere.
- **Beta følger stabil.** En offisiell utgivelse promoteres nå til både stabil
  og beta, så beta-testerne aldri kjører eldre enn flåten.
  `promote-release.mjs` godtar et rent tagg på beta, mens et beta-tagg
  fortsatt aldri når stabil. Ring-drift-vakten måler beta mot den høyeste av
  beta og stabil, og runbooken har fått steget. Worker-siden kom i
  sunday-telemetry #11.

## v0.19.1 — vedlikehold

Ingen brukersynlige endringer. Tre etterslepspunkter fra F2-runden.

- **Typesikkerhet.** `runPreflight` i skallets API-kontrakt var en håndskrevet
  tvilling av den genererte ts-rs-bindingen; nå peker den på bindingen selv
  (`PreflightFinding`), så en omdøping i Rust stopper `npm run typecheck` i
  stedet for å gi tomme felter på skjermen. Samme klasse som F2-A-E lukket for
  editor/eksport-sømmen.
- **Windows-CI.** De to prosess-timing-testene spawnet `true`, som på
  `windows-latest` løses til Git for Windows' MSYS-coreutils — kald oppstart
  koster sekunder etter `spawn()` og sprengte testens budsjett. Nå native
  `cmd /C exit 0`, et klokkeuavhengig bevis på at barnet avsluttet selv, og
  romsligere budsjett kun på Windows.
- **Dokumentasjon i koden.** To dok-kommentarer i eksportmotoren satt på hver
  sin gale funksjon etter en tidligere omorganisering.

## v0.19.0 — sju språk, Windows som virker, og ettermiddagsflyten

Stor runde etter F1: språkrunden, tre nye granskinger (ettermiddagsflyten,
Windows-brukeren, lydkjeden) og restene fra F1.

- **Sju språk.** Svensk, dansk, tysk, fransk og polsk er komplette og aktive
  (584 nøkler hver); tre tellinger ble ekte flertallsgrupper.
- **Windows.** Auto-oppdatering drepte sin egen installer — fikset; ingen
  svarte konsollvinduer; videoopptak fanges som MKV med gjenopprettingsmanifest;
  maskinen holdes våken fra vekking til opptak; ASIO-drivere lastes bare ved
  behov; capture- og papirkurvmapper skjules; OneDrive-varsel; CI kjører nå
  testene på Windows.
- **Søndagsfeil.** «Test vekking» slettet søndagens vekketimere; Escape i
  «Stoppe opptaket?» stoppet opptaket; etter en reload visste ikke appen at det
  tas opp. Alle tre fikset.
- **Eksport.** Feil som ikke ble vist; dobbeltklikk ga to eksporter som ødela
  hverandre; halve filer med ferdig navn; ingen diskvakt; papirkurv-skjøten
  (retensjon vs. åpen fil, «Fant ikke fila»-banner, biblioteket skjuler
  slettede rader etter omstart).
- **Lyd.** Kompressorens «2 dB» var +6 dB, limiteren opphevet sitt eget tak,
  gate-terskelen ble 0; loudnorm falt stille til dynamisk modus — nå ærlig
  nivå i kvitteringen; kanaldiagnosen målte feil kanal; forhåndsbufferen mistet
  300 ms og skjøtet uten fade; åtte mindre rydderier; #111 (nivåuavhengig
  prekendeteksjon) merget.
- **UI.** Space/R starter opptaket, ⌘F/Ctrl+F søker; førstegangsoppsettets
  sjekkliste folder kortene ut på stedet; sømmen mellom Rust og skallet er
  pinnet (tre reelle avvik funnet).
- **Motor.** RecordingContext; norsk ut av motoren del 2; mørke kommandoer
  ryddet; docs og riggdag à jour.

## v0.18.0-beta.1 — resten av F1-gjennomgangen til beta-ringen

Andre og siste runde fra gjennomgangen av hele appen: planlegger- og
motorkorrekthet, søndagsvarsler på riktig språk, en håndfull renderer- og
tilgjengelighetsfunn, og grunnmuren til et kommende e-postrelé som ingen bruker
ser noe til ennå.

### Et opptak som blir stoppet og startet på nytt kan ikke lenger skrives over av det gamle

Stopper du et opptak og starter et nytt med én gang, mens det forrige ennå
holder på med sin egen avslutning (sammenslåing og leveranse-enkoding av en
gudstjeneste tar minutter), kunne den gamle økten før eller siden skrive
`Stopped` og en tømt nedtelling over det NYE opptaket som fortsatt gikk —
skjermen sa «Stoppet» mens kveldsmøtet ble tatt opp usynlig. Hver skrivevei til
den delte tilstanden går nå gjennom én vakt som nekter en foreldet økt å skrive
noe som helst.

([#212](https://github.com/SundaySuite-app/sundayrec/pull/212))

### Et planlagt opptak som ikke ble gjort, sier nå faktisk ifra

To ting rettet sammen. To planlagte opptak på nøyaktig samme klokkeslett (en
ukentlig luke og et spesialopptak) ga tidligere to opptaksstarter der den andre
drepte den første etter et brøkdels sekund; nå vinner nøyaktig ett. Og har
appen krasjet midt i en gudstjeneste, telles ikke lenger søndagen som «gikk
glipp av» bare fordi sammenslåingen av det gjenopprettede opptaket ennå ikke er
ferdig. Samtidig fikk løftet i innstillingene — e-post «når et opptak feiler
eller et planlagt blir hoppet over» — endelig sin andre halvdel: en søndag som
faktisk ikke ble tatt opp, sender nå den e-posten, uavhengig av det nye reléet
under.

([#213](https://github.com/SundaySuite-app/sundayrec/pull/213),
[#219](https://github.com/SundaySuite-app/sundayrec/pull/219))

### Norsk ut av motoren — varslene dine kommer nå på ditt eget språk

Skjermvarsler og e-poster fra planleggeren og opptaksmotoren — «planlagt opptak
startet», «ble ikke gjort», feilmeldinger fra selve opptaket — var alltid
norske uansett hvilket av de sju språkene appen sto på, fordi denne ene flaten
aldri ble oversatt da resten av grensesnittet ble det. Alle disse setningene
er nå oversatt til alle sju språk, og en ny automatisk vakt stopper enhver
fremtidig norsk streng som sniker seg inn i motoren igjen.

([#224](https://github.com/SundaySuite-app/sundayrec/pull/224))

### Renderer-korrekthet: en innstilling lagres når vinduet lukkes, en feil vises i stedet for en halv skjerm

Endret du en innstilling og lukket vinduet innenfor det korte tidsvinduet før
den ble skrevet til disk, kunne endringen forsvinne uten varsel — lagringen
skjer nå også når vinduet skjules eller appen avsluttes. Et uventet
render-unntak rev tidligere ned hele skjermbildet uten at noen fikk se hva som
skjedde; det vises nå som et banner med en «Kopier»-knapp til support. Og en
eksport som fullfører etter at du har åpnet en annen fil, skriver ikke lenger
kvitteringen (eller sletter utkastet) for feil fil.

([#210](https://github.com/SundaySuite-app/sundayrec/pull/210),
[#217](https://github.com/SundaySuite-app/sundayrec/pull/217))

### Kirkeprofilens språkvalg lyver ikke lenger for migrerte menigheter, og «Vis i Finder» sier ifra ved feil

En menighet migrert fra det gamle skallet med et pauset språk (tysk, fransk,
polsk …) fikk se «Norsk» i språkvelgeren uansett hva som faktisk var lagret —
boksen viser nå riktig, deaktivert rad med en forklarende linje under. «Vis i
Finder» i eksport-kvitteringen varslet tidligere ikke om noe når den feilet;
den gjør det nå, som i Bibliotek og Opptak.

([#215](https://github.com/SundaySuite-app/sundayrec/pull/215),
[#217](https://github.com/SundaySuite-app/sundayrec/pull/217))

### Vekking: færre bakgrunnsprosesser under et opptak, og en «Test vekking»-knapp

Sjekken av om datamaskinens vekking fortsatt er armert kjørte tidligere hvert
minutt uansett — inkludert under en hel gudstjeneste den ikke kunne endre seg
i. Den kjører nå bare når noe som faktisk kan ha endret svaret skjer, aldri
mens et opptak pågår. Under Innstillinger → Avansert kan du nå trykke «Test
vekking om 2 minutter» og se med egne øyne at det virker, i stedet for å vente
til en søndag avgjør det.

([#216](https://github.com/SundaySuite-app/sundayrec/pull/216),
[#217](https://github.com/SundaySuite-app/sundayrec/pull/217))

### i18n-oppskriften også i resten av renderen, og en gammel mikser fjernet

Seks native fildialoger (lagringsprofil, mediefiler …) viste norsk tekst
uansett appens språk. Fem setninger som limte sammen en oversatt streng og en
verdi i fast rekkefølge er nå hele katalogmaler, klare for språk med annen
ordstilling. En hel gammel mikser-brukergrensesnitt som ingenting lenger kalte
er fjernet.

([#208](https://github.com/SundaySuite-app/sundayrec/pull/208))

### Sjekklistens «Sett opp» er ikke lenger en enveis-utgang

Trykket du «Sett opp» på et av punktene i førstegangs-sjekklisten («Klar til
søndag»), endte du utenfor sekvensen — og siden fullføringen aldri ble
stemplet, kjørte hele fem-spørsmålsrunden på nytt fra begynnelsen neste gang
appen startet. En «Fortsett oppsettet»-chip fører deg nå rett tilbake til
sjekklisten.

([#218](https://github.com/SundaySuite-app/sundayrec/pull/218))

### Kvitteringen ruller til seg selv, dempet tekst er lettere å lese, og overlegget sier igjen at du kan lukke vinduet

«Opptaket er lagret»-kortet kunne stå langt under det synlige vinduet uten at
noe fortalte deg det var der; det ruller nå til midten av skjermen og tar
fokus. Dempet tekst (hint-linjer, forklaringer) hadde for lav kontrast mot
bakgrunnen og er hevet til WCAG AA. Og hintet om at opptaket fortsetter i
bakgrunnen når du lukker vinduet — sant siden vinduet fikk lov til å skjules i
stedet for å avslutte opptaket — står igjen på skjermen. I tillegg: dialogens
brødtekst er nå koblet til skjermlesere, og knappenes treffflater er målt og
låst med en regresjonstest.

([#220](https://github.com/SundaySuite-app/sundayrec/pull/220),
[#222](https://github.com/SundaySuite-app/sundayrec/pull/222))

### Appen viser endelig hva som er nytt når en oppdatering er klar

Releasenotatet har alltid ligget i oppdateringsmanifestet, signaturverifisert
og alt — men ble lest inn og kastet uten at noen så det. Banneret og raden
under Avansert viser nå notatet selv, klippet med «Vis mer» når det er langt,
og identisk med det du leser her.

([#221](https://github.com/SundaySuite-app/sundayrec/pull/221),
[#222](https://github.com/SundaySuite-app/sundayrec/pull/222))

### Loggen du kopierer til support inneholder ikke lenger kontonavnet ditt

`sundayrec.log` skrubbet allerede hemmeligheter, men aldri den lokale
filstien — kopierte du loggen inn i en support-melding, sto ditt eget
OS-kontonavn i klartekst i banen til opptaksmappen. Begge skrubberne kjører nå
i samme omgang. I tillegg: en god del død kode er fjernet, og to hull i
gate-dekningen (bindings-sjekken så ikke helt nye filer; en test-lane kunne
hoppe stille over sin egen kjerneassert) er tettet.

([#223](https://github.com/SundaySuite-app/sundayrec/pull/223))

### Diagnose sier hvor rapporten skal sendes, og en driftsguide for frivillige

«Kopier full rapport» i Diagnose har nå en linje under som sier hvor den skal
sendes — et GitHub-issue eller support-e-posten, aldri sikkerhetsproblemer på
e-post. Ny `docs/archive/FRIVILLIG.md` er en norsk driftsguide for den som står ved
skjermen uten en utvikler i rommet: installere, gi tilgang, ta opp, lese
bannerfarger, og hvem man kontakter. Et par docs-referanser som hadde driftet
ut av sync med koden er også rettet.

([#214](https://github.com/SundaySuite-app/sundayrec/pull/214))

### Grunnmuren til e-postreléet — ingenting synlig for noen ennå

Rutingmatrisen, e-postmalene på alle sju språk og utboksens porter
(rate-grense, ferskhet, «send aldri to ganger»), pluss selve utboksen, pumpa,
de fem kommandoene og innstillingen den styres av. Alt er strukturelt inert
til brukergrensesnittet som lar en frivillig faktisk melde seg på, kommer i en
senere runde — pumpa spawner ikke uten et abonnement, og ingen meny eller
knapp i appen peker hit ennå.

([#187](https://github.com/SundaySuite-app/sundayrec/pull/187),
[#202](https://github.com/SundaySuite-app/sundayrec/pull/202),
[#219](https://github.com/SundaySuite-app/sundayrec/pull/219))

### Småting

En linje i `docs/archive/APP-SHELL.md` påsto fortsatt at overleggets «du kan lukke
vinduet»-hint ikke var lagt tilbake på skjermen; det ble det i denne runden,
og linja er rettet.

## v0.17.2-beta.1 — søndagsfiksene til beta-ringen

Fire rettelser fra en gjennomgang av hele appen, samlet i en rask runde foran
resten som kommer i neste versjon.

### Opptaksfeil snakker nå til deg, ikke bare til loggen

Fryser lydenheten et øyeblikk midt i et opptak — en løs USB-kontakt, et
vaklende kabel — og motoren kobler til igjen på egen hånd, gikk koden
`stuck_recording` tidligere ut på den TERMINALE feilkanalen: opptaksoverlegget
forsvant fra skjermen, menylinjeikonet viste feil, og det gikk ut både
native-varsel og e-post om at opptaket feilet — mens opptaket i virkeligheten
fortsatte. Denne typen forbigående glipp går nå ut som en advarsel i stedet:
overlegget står, telleren fortsetter, og ingen falsk feilmelding sendes. Gir
gjenkoblingen opp for godt, kommer den ekte feilen (og e-posten) da, ikke før.

Fire andre feilkoder — opptaket som ikke klarer å starte i tide, ffmpeg-
motoren som dør midt i, kameraet som ikke åpner, sammenslåingen som feiler —
viste tidligere alle det samme runde banneret uansett årsak. Hver har nå sin
egen setning som sier hva som faktisk skjedde og hva som ble reddet. En
ukjent kode faller fortsatt tilbake på en generisk setning, pluss motorens
egen linje som detalj — aldri koden selv. En ny gate
(`scripts/check-error-codes.mjs`) holder Rust-kildene og
oversettelsestabellen i sync fra nå av.

([#198](https://github.com/SundaySuite-app/sundayrec/pull/198))

### Papirkurven overlever strømbrudd og samtidig rydding

Papirkurvens manifest — appens eneste kobling fra en flyttet fil tilbake til
der den kom fra — skrives nå atomisk, med én skriver om gangen. Går strømmen
midt i en flytting, eller rydder to prosesser samtidig, blir manifestet aldri
stående halvferdig eller usynlig for «Angre»: et slettet opptak kan ikke
lenger forsvinne sporløst. Et manifest som likevel blir ulesbart, døpes om i
stedet for å bli overskrevet, og varsler deg om det i stedet for å late som
ingenting.

([#199](https://github.com/SundaySuite-app/sundayrec/pull/199))

### Historikken mister ikke et opptak fordi disken var travel

SQLite-databasen bak opptakshistorikken kjører nå i WAL-modus i stedet for
standardens rollback-journal. Før kunne en skrivning som traff en treg disk
samtidig som en annen intern skriving, låse hele databasefila til
tidsavbruddet rant ut — og opptaket havnet aldri i Historikk, selv om selve
lydfila lå trygt på disken. WAL lar lesere og skrivere jobbe side om side;
diagnoserapporten viser nå hvilken journalmodus installasjonen faktisk kjører.

([#207](https://github.com/SundaySuite-app/sundayrec/pull/207))

### Småting

Dokumentasjonstekster som ikke lenger stemte — blant annet en pålogging appen
ikke lenger har, og versjonsnumre som gikk ut på dato i distribusjonsguiden —
er rettet, med en ny automatisk vakt som holder dem sanne
([#203](https://github.com/SundaySuite-app/sundayrec/pull/203)). En
avhengighet med et sikkerhetsvarsel er oppdatert
([#196](https://github.com/SundaySuite-app/sundayrec/pull/196)).

## v0.17.1-beta.1 — vedlikeholdsrunden, til beta-ringen først

Runden etter det store redesignet: verktøy og ærlighet, ingen nye flater å lære.

### «Slett gamle opptak» holder endelig ord

Bryteren fantes, tallet ble lagret — men ingenting ryddet. Nå flyttes opptak
eldre enn grensen til papirkurven (som teksten alltid har lovet), og papirkurven
sletter for godt etter sine 30 dager. To sjanser til å angre, som resten av appen.

### Diagnose er tilbake

Under Innstillinger → Avansert: én «Kjør»-knapp som sjekker lydenheter, valgt
enhet, mikrofontilgang, opptaksmotoren og en ekte lydprøve — med funnene
forklart på norsk og «Kopier full rapport» til support. «Diagnostikk» i
menylinja åpner den direkte. Pluss et test-opptak på ti sekunder.

### Lettere å treffe

Utvid-pilene på kortene og bryterne i Innstillinger har fått større
trykkflater — samme utseende, lettere å treffe med musa (og fingre).

### Småting

Tekster som pekte på skjermer fra før ombyggingen er rettet, «Fjern passord»
for e-postserveren virker (og vises bare når et passord faktisk er lagret),
og en god del død motorkode er fjernet.

## v0.17.0 — Opptak · Redigering · Eksportering

Dette er den største endringen SundayRec har hatt, og den har ligget på
beta-ringen siden august. Alt appen gjorde før, gjør den fortsatt — det er
_å finne fram_ som er nytt. Kommer du fra v0.15, får du alt som har skjedd
siden: det nye skallet, kontrollrommet på Opptak-siden, kamerabildet, de tre
stedene nederst, og en håndfull ting som beskytter opptaket ditt.

### Tre steder, nederst, i den rekkefølgen du gjør dem

Før var det fem sider, åtte faner og 65 innstillinger, tegnet for noen som
allerede visste hvordan appen virket. Nå er det **tre steder**, som ikoner
nederst i vinduet — venstre mot høyre, slik en gudstjeneste faktisk blir til:

- **Opptak** — der du tar opp, og der du gjør alt klart.
- **Redigering** — der opptakene ligger, og der du klipper i dem.
- **Eksportering** — der den ferdige fila blir laget.

Øverst står bare merket og navnet på menigheten. Nederst, ved siden av de tre:
statuslinjen til venstre — én setning som alltid er sann — og versjonen og et
**tannhjul** til høyre. Bak tannhjulet ligger det som ikke hører til en søndag:
hvilken kirke dere er, og Avansert.

Venstrekanten er borte. Den brukte en sjettedel av bredden på å holde tre
knapper, og den plassen er nå til innholdet.

### Alt du trenger før gudstjenesten står på Opptak-skjermen

Før sa Opptak-siden hva som var galt og sendte deg videre for å rette det — og
tilbake, og til en tredje skjerm. De fem minuttene før gudstjenesten gikk med
på å lete.

Nå redigeres alt viktig **der det brukes**:

- **Venstre side er det levende:** hvor lyden kommer fra, om vi hører den, og
  den store Start-knappen. Under den står når neste automatiske opptak går, og
  hva du tok opp sist. Den halvdelen flytter seg aldri.
- **Høyre side er klargjøringen:** kamerabildet øverst, og under det fem kort —
  _Hvor skal opptakene? · Hvilken kvalitet? · Ta med kamera · Ta opp
  automatisk · Hvem får beskjed hvis noe går galt?_

Hvert kort viser svaret som gjelder nå. Trykker du «Endre», folder **hele
skjermen** for det spørsmålet seg ut på stedet — den samme skjermen du fikk
første gang du satte opp appen, ikke en forenklet kopi. Start-knappen blir
stående synlig mens du gjør det. De to tilleggene — kamera og automatisk
opptak — har ingen «Endre»: bryteren deres åpner kortet, og slår du dem av,
lukkes det igjen.

Er vinduet smalt, legger de to kolonnene seg under hverandre i samme rekkefølge.

### Kameraet viser et bilde — før opptaket, og mens det går

Før sto det bare navnet på kameraet. Et navn ser nøyaktig likt ut med lokk på
linsen, så et dødt kamera ble først oppdaget når fila ble åpnet dagen etter.

- **På Opptak**, når «Ta med kamera» er på: et bilde av det kameraet faktisk
  ser, med et merke i hjørnet som sier hvilken størrelse og bildefrekvens det
  **leverer** — ikke hva innstillingen ba om. Et 720p-kamera under en
  1080p-profil skal være synlig her.
- **Mens opptaket går:** det samme bildet i opptaksvinduet, under målerne,
  hentet fra opptaket selv.

Går noe galt, sier bildet hva: «Kameratilgang nektet — sjekk
Systeminnstillinger» er noe annet enn «Kamera svarte ikke — er det i bruk av et
annet program?», og de to har hvert sitt neste steg. Etter at et opptak er
stoppet, kommer bildet tilbake av seg selv etter et par sekunder — opptaket må
bli ferdig med kameraet først.

### Redigering er et sted, ikke noe som åpner seg

Opptakene ligger under **Redigering**. Hver rad heter når den ble tatt opp
(«Søndag 16. august 2026 · 11:00»), ikke hva fila heter. Sletter du noe, får du
«Angre», og det du sletter havner i en papirkurv som alltid er der.

Åpner du et opptak, blir du **stående på samme sted** — lista bytter til
arbeidsflaten, og «Til biblioteket» tar deg tilbake til lista uten at noe
flytter seg under deg.

Og du er ikke bundet til dine egne opptak: **«Åpne fil…»** står alltid øverst i
lista, og du kan **dra en fil rett inn i vinduet**. Er opptaket gjort på en
annen opptaker, hører det like fullt hjemme her.

Selve redigeringen er **to steg** nå: **Klipp** og **Lyd**. Steg 1 åpner med
det eneste spørsmålet man har — _er dette prekenen?_ Forslaget står der
allerede, og «Behold bare prekenen» er ett klikk. Steg 2 er lydforbedringen,
med en før/etter-lytting som er ekte, og en avansert mikser for den som vil ha
den.

### Eksportering er sitt eget sted — og alltid ett klikk unna

Eksporten var før et steg inne i redigeringen. Nå er det en destinasjon, og den
er **aldri tom**: har du redigert noe i denne økta, står det øverst med én
knapp — «Gjør klar». Har du ikke det, står det siste opptaket der i stedet, og
sier at det er dét det er. Under ligger en kort liste over de andre opptakene,
og «Åpne fil…» for alt annet.

To spørsmål, ikke ti: **hvilket format**, og **hvor**. Bitraten følger
kvalitetsvalget du allerede har gjort, lydbehandlingen står i steg 2 og gjentas
ikke, og «Ta med video» dukker bare opp når opptaket faktisk har video.
Originalen røres aldri — det blir en ny fil ved siden av.

En eksport som går, **fortsetter å gå** om du ser på noe annet i mellomtiden,
og kvitteringen står der når du kommer tilbake.

### Tettere, uten at noe ble vanskeligere å treffe

Skjermen er strammet inn overalt: mindre luft rundt kortene, en lavere
Start-knapp, kortere rader. De to båndene øverst og nederst tar til sammen
hundre piksler der venstrekanten tok to hundre — og innstrammingen henter inn
det de kostet: på et vanlig vindu står Start-knappen synlig selv når du har
foldet ut lydkortet ved siden av den. Ingen knapp ble mindre å treffe.

### Opptaket ditt er bedre beskyttet

- **Avslutt midt i et opptak spør én gang til.** Trykker du Cmd+Q eller
  «Avslutt» mens gudstjenesten tas opp, avsluttes ingenting med det første: et
  varsel forteller at det tas opp, og et nytt trykk innen ti sekunder stopper
  opptaket ryddig — og appen blir stående til fila er ferdig skrevet. På macOS
  gikk «Avslutt» tidligere helt utenom appens egen avslutningsvei og drepte
  prosessen midt i lagringen; det hullet er lukket.
- **Oppdateringens «Start på nytt» venter også.** Den stopper opptaket ryddig
  og blir stående til fila er skrevet, før den nye versjonen starter.
- **Å lukke vinduet stopper ikke opptaket.** Vinduet skjules i stedet, opptaket
  går videre, og SundayRec blir stående i menylinja (systemstatusfeltet på
  Windows). Uten et opptak i gang avslutter lukkeknappen appen som før.
- **Vekking fra dvale respekterer «Ta opp automatisk».** Slo du av bryteren men
  beholdt søndagstidene, vekket maskinen seg likevel — og meldte de avbestilte
  vekkingene som «mangler». Begge deler er rettet.
- **«Ta opp automatisk» kan slås av uten å miste tidene**, og nye
  installasjoner får 15 sekunders **forhåndsbuffer**, så lyd fra like før du
  trykket Start blir med.

### Mindre ting du kanskje merker

- **Ingen knapp lyver.** En knapp som er av, sier hvorfor. «Start opptak» var
  grå fordi ingen lydkilde var valgt, og det sto ingen steder.
- **Ingenting sier «alt er i orden» når det ikke er det.** Enhetskortet malte
  «Tilkoblet ✓» for en innstilling ingen hadde satt. Nå står det gult og sier
  hva som mangler.
- **Farlige spørsmål er snudd riktig vei.** «Stoppe opptaket?» har «Fortsett å
  ta opp» som standardvalg — trykk-Enter-svaret skal aldri være det som
  avslutter gudstjenesteopptaket.
- **Tall er ærlige.** Et opptak på 20 sekunder står som «Under 1 min», ikke
  «0 min». Er lengden ukjent, står det «—».
- **Alt kan leses.** Håndtakene som viser hvor prekenen begynner og slutter er
  ekte knapper som kan flyttes med piltastene. Farger, kontrast og bevegelse
  følger det maskinen er stilt inn på.
- **Gamle lenker og snarveier lander fortsatt riktig.** Alt som pekte til en
  innstillingsfane åpner nå kortet som eier spørsmålet, ferdig utfoldet.
  «Åpne opptaksmappen» i menylinja åpner mappa og lander på Redigering.
- **På Mac ligger ikke merket lenger under de tre vindusknappene.**

### Dette er borte, og det er med vilje

Notatet på et opptak vises, men kan ikke lenger redigeres · filterbrikkene i
historikken (søket gjør jobben) · månedskalenderen (faste tider og
spesialopptak er to lister under Avansert) · eksportvinduet ·
Diagnose-skjermen · «Normaliser»-bryteren (nivået bestemmes av profilen eller
mikseren, aldri av to ting samtidig) · intro/outro-jingler. Det som ikke ble
bygget på nytt, er skrevet ned — ikke glemt.

**Språk:** appen er på norsk og engelsk. Svensk, dansk, tysk, fransk og polsk
kommer tilbake i en egen oversettelsesrunde — vi ryddet først bort 653
tekststrenger som ikke lenger vises noe sted, så oversetterne slipper å bruke
tid på skjermer som ikke finnes.

_De tre beta-postene under er historikken bak denne utgivelsen; ingenting i dem
er nytt i forhold til det som står over._

## v0.16.0-beta.2 — kontrollrommet

Beta-ringen prøvde det nye skallet og sa fra. Dette er svaret: logoen er
tilbake, innstillingene har flyttet dit de hører hjemme, kameraet viser et
bilde — og alt du trenger før gudstjenesten står på én skjerm.

(Dette erstatter to setninger under v0.16.0-beta.1: at appen har tre steder —
den har to og et tannhjul — og at det levende kamerabildet under opptak er
borte. Det er tilbake.)

### Logoen er tilbake

Det nye skallet malte en gul boks med en «S» i. Det var en plassholder som ble
med lenger enn den skulle, og resultatet var at man ikke kjente igjen sin egen
app. Merket du har brukt i to år står øverst til venstre igjen — den samme
tegningen, ikke en ny som ligner.

### Innstillinger har flyttet ned på et tannhjul

Før sto Oppsett som et av tre steder i venstrekanten, ved siden av Opptak og
Bibliotek. Det ga inntrykk av at innstillinger er noe man går til like ofte som
man tar opp, og det stemmer ikke: dere setter opp appen én gang og tar opp hver
søndag.

Nå er det **to steder** — Opptak og Bibliotek — og et **tannhjul nederst**, over
statuslinjen, akkurat der det sto i den gamle appen. Bak tannhjulet ligger det
som ikke hører til en søndag: hvilken kirke dere er, og Avansert.

### Alt du trenger før gudstjenesten står på Opptak-skjermen

Dette er den største endringen i denne runden. Før sa Opptak-siden hva som var
galt og sendte deg til Oppsett for å rette det — og tilbake, og til en tredje
skjerm. De fem minuttene før gudstjenesten gikk med på å lete.

Nå redigeres alt viktig **der det brukes**:

- **Venstre side er det levende:** hvor lyden kommer fra, om vi hører den, og
  den store Start-knappen. Den halvdelen flytter seg aldri.
- **Høyre side er klargjøringen:** kamerabildet øverst, og under det fem kort —
  _Hvor skal opptakene? · Hvilken kvalitet? · Ta med kamera · Ta opp
  automatisk · Hvem får beskjed hvis noe går galt?_

Hvert kort viser svaret som gjelder nå. Trykker du «Endre», folder **hele
skjermen** for det spørsmålet seg ut på stedet — den samme skjermen du fikk
første gang du satte opp appen, ikke en forenklet kopi. Start-knappen blir
stående synlig mens du gjør det, og du lukker kortet igjen når du er ferdig.
De to tilleggene — kamera og automatisk opptak — har ingen «Endre»: bryteren
deres åpner kortet, og slår du dem av, lukkes det igjen.

Er vinduet smalt, legger de to kolonnene seg under hverandre i samme rekkefølge.

### Kameraet viser et bilde — før opptaket, og mens det går

Før sto det bare navnet på kameraet. Et navn ser nøyaktig likt ut med lokk på
linsen, så et dødt kamera ble først oppdaget når fila ble åpnet dagen etter.

- **På Opptak**, når «Ta med kamera» er på: et bilde av det kameraet faktisk
  ser, med et merke i hjørnet som sier hvilken størrelse og bildefrekvens det
  **leverer** — ikke hva innstillingen ba om. Et 720p-kamera under en
  1080p-profil skal være synlig her.
- **Mens opptaket går:** det samme bildet i opptaksvinduet, under målerne,
  hentet fra opptaket selv.

Går noe galt, sier bildet hva: «Kameratilgang nektet — sjekk
Systeminnstillinger» er noe annet enn «Kamera svarte ikke — er det i bruk av et
annet program?», og de to har hvert sitt neste steg. Etter at et opptak er
stoppet, kommer bildet tilbake av seg selv etter et par sekunder — opptaket må
bli ferdig med kameraet først.

### Mindre ting du kanskje merker

- **Ett spørsmål ble stilt to ganger.** «Skal SundayRec ta opp hver søndag av
  seg selv?» sto rett over kortet «Ta opp automatisk», med den samme setningen
  under seg. Det ene er borte.
- **Kamerakortet navngir ikke et kamera som ikke skal brukes.** Er «Ta med
  kamera» slått av, står det hva tillegget gjør — ikke hvilken enhet som er
  valgt. Et kameranavn på et avslått tillegg leses som «dette skjer».
- **Klarte ikke appen å lese kameralista**, sier den det nå — før sa den «ingen
  kameraer funnet», og sendte deg for å sjekke en kabel som var i orden når
  svaret lå i en tillatelse.
- **Skjermlesere får vite at et kort folder seg ut**, i stedet for å møte en
  knapp som «gjør noe» og en ny skjerm som dukker opp uten forklaring.
- **Gamle lenker lander fortsatt riktig.** Alt som pekte til en
  innstillingsfane åpner nå kortet som eier spørsmålet, ferdig utfoldet, i
  stedet for en fane som ikke finnes lenger.
- **På Mac ligger ikke merket lenger under de tre vindusknappene** øverst til
  venstre.

## v0.16.0-beta.1 — det nye SundayRec, til beta-ringen først

Hele skallet er tegnet på nytt for en frivillig som aldri har sett appen.
Beta-ringen får den første runden; si fra om alt som skurrer før den går bredt.

### SundayRec har fått nytt utseende — tre steder: Opptak · Bibliotek · Oppsett

Dette er den største endringen appen har hatt. Alt SundayRec gjør, gjør den
fortsatt; det er _å finne fram_ som er nytt.

Før var det fem sider, åtte faner og 65 innstillinger, tegnet for noen som
allerede visste hvordan appen virket. Nå er det **tre steder**, og de heter det
de er:

- **Opptak** — der du tar opp. Én knapp. Over den står det hva lyden kommer fra
  og om vi faktisk hører den; under står det hva som skjer videre.
- **Bibliotek** — der opptakene ligger. Hver rad heter når den ble tatt opp
  («Søndag 16. august 2026 · 11:00»), ikke hva fila heter. Sletter du noe, får
  du «Angre», og det du sletter havner i en papirkurv som alltid er der.
- **Oppsett** — fem spørsmål, ikke 65 brytere: _Hvilken lyd? Hvor skal
  opptakene? Hvilken kvalitet? Hvilken kirke? Hvem får beskjed hvis noe går
  galt?_ Svar én gang, så er dere klare hver søndag. Alt de fleste aldri trenger
  å røre er samlet under **Avansert**, med en trygg standard.

Og **Rediger**, som ikke er et sted man går, men noe et opptak åpner seg i: tre
steg — **Klipp → Lyd → Eksporter**. Steg 1 åpner med det eneste spørsmålet man
har: _er dette prekenen?_ Forslaget står der allerede, og «Behold bare prekenen»
er ett klikk.

**Det som er annerledes, og hvorfor:**

- **Ingen knapp lyver.** En knapp som er av, sier hvorfor den er av. «Start
  opptak» var grå fordi ingen lydkilde var valgt, og det sto ingen steder.
- **Ingenting sier «alt er i orden» når det ikke er det.** Enhetskortet malte
  «Tilkoblet ✓» for en innstilling ingen hadde satt. Nå står det gult og sier
  hva som mangler.
- **Ingen knapp gjør ingenting.** Finnes ikke skjermen ennå, finnes ikke
  knappen heller. En død knapp lærer bort at knappene i denne appen ikke er til
  å stole på, og den lærdommen overlever knappen.
- **Farlige spørsmål er snudd riktig vei.** «Stoppe opptaket?» har «Fortsett å
  ta opp» som standardvalg. Det er trykk-Enter-svaret, og det skal aldri være
  det som avslutter gudstjenesteopptaket.
- **Tall er ærlige.** Et opptak på 20 sekunder står som «Under 1 min», ikke
  «0 min». Et opptak der lengden ikke er kjent står som «—», og sier ingenting.
- **Alt kan leses.** Håndtakene som viser hvor prekenen begynner og slutter er
  ekte knapper som kan flyttes med piltastene, ikke firkanter tegnet på et
  lerret. Farger, kontrast og bevegelse følger det maskinen er stilt inn på.

**Dette er borte, og det er med vilje:** notatet på et opptak vises, men kan
ikke lenger redigeres · filterbrikkene i historikken (søket gjør jobben) ·
månedskalenderen (faste tider og spesialopptak er to lister under Avansert) ·
eksportvinduet (eksport er et steg) · Diagnose-skjermen · det levende
kamerabildet under opptak. Det som ikke ble bygget på nytt, er skrevet ned —
ikke glemt.

**Språk:** appen er på norsk og engelsk. Svensk, dansk, tysk, fransk og polsk
kommer tilbake i en egen oversettelsesrunde — vi ryddet først bort 653
tekststrenger som ikke lenger vises noe sted, så oversetterne slipper å bruke
tid på skjermer som ikke finnes.

### Avslutt midt i et opptak spør nå én gang til, og venter til fila er trygg

Trykket du Cmd+Q eller «Avslutt» mens gudstjenesten ble tatt opp, avsluttet
SundayRec på flekken. Nå gjør den ikke det: første trykk avslutter ingenting, og
et varsel forteller at det tas opp og at du kan trykke Avslutt igjen innen ti
sekunder hvis du virkelig mener det.

Gjør du det, stoppes opptaket ryddig — og appen blir stående til fila er ferdig
skrevet, i stedet for å forsvinne midt i lagringen. Har du alt trykket Stopp og
opptaket lagres, spør ikke appen på nytt; den venter til fila er trygg og
avslutter så av seg selv. Må du ut med én gang uansett, avslutter et nytt trykk
umiddelbart.

Uten opptak avslutter Avslutt på første trykk, akkurat som før. (Dette erstatter
setningen under v0.15.1-beta.1 om at Avslutt-valget «stopper fortsatt opptaket
med vilje».)

På macOS var Avslutt dessuten helt uavskjærbart før nå: valget gikk utenom
appens egen avslutningsvei og drepte prosessen uten å stoppe opptaket i det hele
tatt. Menylinja øverst på skjermen er bygget om for å lukke det hullet — den ser
lik ut som før.

### Oppdateringens «Start på nytt» venter også på opptaket ditt

Vernet over dekket Cmd+Q og «Avslutt» — men ikke oppdateringen. Trykket du
«Start på nytt og installer» mens gudstjenesten ble tatt opp, stoppet SundayRec
opptaket og byttet ut seg selv med én gang, midt i lagringen. Fila kunne gå tapt
på nøyaktig samme måte som før.

Nå stopper omstarten opptaket ryddig og BLIR STÅENDE til fila er ferdig skrevet
— historikkraden og leveransefila skal finnes — før den nye versjonen starter.
Er du alt i gang med å avslutte, står omstarten over: oppdateringen ligger klar
på disken og tas i bruk neste gang du starter appen.

### Vekking fra dvale respekterer «Ta opp automatisk»

Slo du av «Ta opp automatisk» men beholdt søndagstidene, vekket maskinen seg
likevel 10:50 på søndag for et opptak appen så nekter å ta. Og
vekkingskontrollen meldte de avbestilte vekkingene som «mangler», altså at noe
var galt med maskinen. Begge deler er rettet: bryteren av betyr ingen vekking,
og ingen forventning om en.

Slår vekkingen feil i bakgrunnen — typisk fordi macOS krever administrator for å
skrive en strømhendelse — står det nå i loggen én gang per oppstart, i stedet
for ingen steder.

## v0.15.1-beta.1

Beta-ringens oppfriskning etter v0.15.0 — samme app, pluss tre endringer i
opptaks-ryggraden som fortjener en runde i ringen før de når alle.

### Å lukke vinduet stopper ikke lenger opptaket

Lukket du vinduet mens gudstjenesten ble tatt opp, stoppet opptaket. Nå skjules
vinduet i stedet: opptaket går videre, SundayRec blir stående i menylinja
(systemstatusfeltet på Windows), og et varsel forteller deg hvor du finner
vinduet igjen. Du henter det tilbake fra menylinja, fra Dock-ikonet på macOS,
eller ved å starte SundayRec på nytt.

Det samme gjelder mens opptaket lagres etter at du har stoppet — akkurat der
kunne en lukking før ødelegge en ellers ferdig fil.

Er det ingen opptak i gang, avslutter lukkeknappen appen som før. Avslutt-valget
(Cmd+Q / «Avslutt» i menylinja) stopper fortsatt opptaket med vilje.

### «Ta opp automatisk» kan slås av uten å miste tidene

Å slå av automatisk opptak sletter ikke lenger den ukentlige tidsplanen —
tidene blir stående og venter til bryteren slås på igjen. Planlagte
spesialopptak (enkeltdatoer) går som før uansett.

### Forhåndsbufferen er på fra start

Nye installasjoner får 15 sekunders forhåndsbuffer — lyd fra like før du
trykket Start blir med i opptaket. Har du allerede valgt en verdi (også 0),
røres den ikke.

## v0.15.0 — SundayRec gjør fire ting

Tar opp gudstjenesten, lar deg redigere opptaket, mikser/mastrer lyden og
eksporterer fila. Denne utgivelsen tar ut alt som ikke tjener de fire — både
fra skjermen og fra koden (som ligger i git-historikken om noen trenger den
igjen). Det er første steg i en større ombygging for frivillige som aldri har
sett appen før; selve det nye utseendet kommer i senere utgivelser. Appen ser
altså ut som før, men har færre knapper, færre innstillinger og trenger ikke
lenger en C/C++-kompilator for å bygges.

Gamle innstillinger og eksporterte profiler leses trygt — feltene som hørte til
det fjernede droppes stille, alt annet beholdes.

### Delingsfunksjonene er ute

- **Sky-backup** (Google Drive / Dropbox / OneDrive) og kortet på Hjem.
- **Podkast-feed (RSS)** og hele Podcast-kortet, inkludert «Forhåndsklargjøring
  og gjennomgang».
- **Gjennomgangskøen** — køen på Hjem, påminnelsene, menylinje-varselet og
  redigeringens «klargjort for publisering»-modus. Redigeringen analyserer nå
  ALLTID opptaket når du åpner det.
- **Webhook** til Slack/Discord/Teams.
- **Sunday-suite-koblingene** (SundaySong, SundayPlan, SundayEdit, SundayStage)
  og `sundayrec://`-lenkene.
- **Episodebilde / cover art** (standardbildet og bildet per opptak).
- **Gmail-innlogging** som e-postvei — e-postvarsler fungerer som før, men
  bare via SMTP (vertsnavn, brukernavn og app-passord).

Beholdt: «Send e-post ved feil» med én mottaker og SMTP-oppsettet, og
diagnostikk (med samtykke). Nøkler du hadde lagret for Google eller SundaySong
ligger igjen i maskinens nøkkelring; slett dem der om du vil
(Nøkkelringtilgang → søk «sundayrec»).

### Innholdsfunksjonene er ute

- **Transkribering** (whisper) — «Transkriber»-knappen, modellnedlastingen,
  SRT/VTT/TXT-eksporten, søket i preken-tekst under Historikk og kortet på
  Hjem. Historikk-søket finner fortsatt filnavn, dato og notat. Transkripsjon
  gjøres bedre av verktøy laget for det, og dette var den eneste delen av appen
  som krevde en C/C++-kompilator for å bygge.
- **Prekenhjelp** (AI-oppsummering, tittel og sitater) — panelet i
  redigeringen og nøkkelfeltet under System. Har du lagt inn en
  Anthropic-nøkkel, ligger den igjen i maskinens nøkkelring; slett den der om
  du vil (Nøkkelringtilgang → søk «sundayrec»). Diagnostikken sender ikke
  lenger hvilke forslag du tok i bruk — spørsmålet om samtykke er det samme,
  det dekker nå mindre.
- **Kapittelmerker** — «Legg til kapitler» og kapittellista. Et opptak som
  allerede har kapitler i sidefila beholder dem, men de vises og eksporteres
  ikke lenger.
- **«Hva appen har lagt merke til» og «Hva appen har justert»** under System,
  og bryteren «La appen lære av rettelsene mine». Rettelsene dine i
  redigeringen («Er ikke dette prekenen?») lagres fortsatt ved opptaket og
  telles (med samtykke) i diagnostikken — det er bare visningen og den lokale
  justeringen som er borte.
- **Video-fanen** har nå ett valg: kamera av/på, hvilket kamera, og om du vil
  beholde en separat lydfil. Oppløsning (1080p eller kameraets maks), 30
  bilder/s, MP4/H.264 og maskinvarekoding på Mac er bestemt én gang for alle.
  Den separate lydfila følger lydformatet du har valgt under Filer.
  Video-eksporten i redigeringen prøver alltid maskinvarekoding først på Mac
  og faller tilbake til programvare om den feiler — bryteren er borte.
- **Døde innstillinger** (felter ingenting leste: inngangsvolum, EQ,
  kompressor, limiter, «trim stillhet», «minimer til menylinje» m.fl.) er
  tatt ut av modellen.

### Polsk grammatikk (fra v0.14.1-beta.1)

Beta-ringen fikk v0.14.1-beta.1 den 10. august: setninger som teller to ting
samtidig bøyde bare det ene tallet på polsk. Flaten den fiksa («Hva appen har
justert») er tatt ut over, men bøyingsmotoren består og brukes av de rundt
førti andre setningene som teller noe.

## v0.14.0 — slankere, og stødigere der det gjelder

### Direkte-siden er fjernet — SundayRec er et opptaksprogram

Live-streaming (Direkte-siden, RTMP-destinasjoner med stream-nøkler,
lower-third-overlays) er tatt ut av appen. Funksjonen var aldri riggverifisert,
og kirker som strømmer har allerede dedikerte verktøy til det — SundayRecs jobb
er opptaket som overlever søndagen. Med på lasset gikk NDI-støtten (som aldri
hadde SDK-et sitt), den frakoblede forhåndsvisnings-motoren for kamera (kameraet
i selve opptaks-overlayet er en egen mekanisme og virker som før) og
cue-broens nettverkshalvdel. Gamle innstillinger med stream-felter leses trygt —
feltene droppes stille, alt annet beholdes. Stream-nøkler du har lagret ligger
igjen i maskinens nøkkelring; slett dem der om du vil (Nøkkelringtilgang →
søk «sundayrec»).

### Lisens

SundayRec er nå åpen kildekode under MIT-lisensen.

### Appen gir ikke lenger opp midt i gudstjenesten

Forsvinner lydenheten under et opptak — en usb-kabel som løsner, en mikser som
starter på nytt — prøvde appen å koble seg til igjen tjue ganger og ga så opp.
Det tok rundt tre minutter. Skjedde det under prekenen, var resten av
gudstjenesten tapt.

Nå måles tålmodigheten i tid i stedet for forsøk: de tre første minuttene
oppfører appen seg nøyaktig som før, og deretter fortsetter den å prøve — i
inntil fire timer — samtidig som den sier tydelig fra om hvor lenge enheten har
vært borte. Den slutter aldri stille.

To ting til i samme gate: appen merker med én gang at enheten er tilbake i
stedet for å vente ut pausen sin, og den holder nå fem sekunder med lyd i
minnet i stedet for ett — så et lite hikk i maskinen ikke koster deg sekunder
av opptaket.

### Riktige tallformer på alle språk

«2 opptak» og «1 opptak» ble før valgt med en enkel regel som bare stemmer på
norsk. For polske brukere ga det grammatisk gale former hele veien; tysk, fransk
og de andre manglet entallsformer flere steder. Nå velges formen etter hvert
språks egne regler.

### Under panseret

- **Oppdateringssjekken** kunne tilby deg en oppdatering til versjonen du
  allerede kjørte. Sammenligningen er nå overlatt til et bredt brukt bibliotek
  i stedet for egen kode.
- **Appen ser tydeligere at et opptak lever.** Signalet den bruker til å avgjøre
  «kom opptaket i gang» og «vokser filen fortsatt» kommer nå fra en maskinlesbar
  kanal i stedet for tekst ment for mennesker — teksten endret seg mellom to
  ffmpeg-versjoner, og et friskt opptak kunne da se dødt ut.
- **Planlagt vekking** av maskinen er skrevet om på Windows og leser nå status
  gjennom systemets eget grensesnitt på macOS. Merk: en test-vekking erstatter
  den planlagte — sett tidsplanen på nytt etterpå.

## v0.13.0 — ryddesjauen

Én dag etter v0.12.0, og hele utgivelsen handler om å gjøre appen ærligere:
fjerne det som ikke virket, få det som så ut som det virket til å faktisk
virke, og luke ut tekst som pekte feil vei.

### Innstillingene har fått ett hjem

All lagring av innstillinger går nå ett sted, i stedet for to halvveis synkroniserte.
Det var todelingen som lå bak feilene i v0.12.0 («automatisk sletting virket
aldri», «kanalbytte ble ikke lagret») — nå er selve årsaken borte, ikke bare
symptomene. Første gang du starter denne versjonen flyttes innstillingene dine
over automatisk; du skal ikke merke noe.

### Brytere som nå gjør det de sier

- **«Varsle når opptak starter/stopper» virker** — de to bryterne lagret valget
  ditt og gjorde ingenting. Nå styrer de faktisk varslene. Feilvarsler kan
  aldri slås av: går et opptak galt, får du beskjed uansett.
- **«Vis vindu ved oppstart» er fjernet** — den gjorde aldri noe, og har ikke
  gjort det på lenge. Borte er også en håndfull andre døde valg og knapper som
  lovte ting appen ikke kunne holde, blant dem en YouTube-kobling som alltid
  feilet med en tom feilmelding.

### Mindre rot, riktigere tekst

- Bytter du språk midt i økta, beholder skjermen nå det den holdt på med, i
  stedet for å nullstille status-tekster til standardverdier.
- Integrasjoner-panelet finnes nå på alle sju språk.
- Flere tekster som pekte til faner eller knapper som ikke finnes, er rettet.
- Sletteknapper ser nå ut som sletteknapper.
- Opprydding av gamle opptak og papirkurven jobber nå garantert i opptaksmappen
  din — en intern uenighet om hvor den lå, kunne før la dem lete i feil mappe.
- Har du oppgradert helt fra den gamle utgaven av SundayRec, kan appen nå finne
  igjen de gamle programfilene dens forgjenger la igjen — de ryddes aldri uten
  at du sier ja.

---

## v0.12.0 — den store kvalitetsutgivelsen

Dette er den første vanlige utgivelsen siden v0.10.0, og den samler seks ukers
kvalitetsarbeid: alt fra beta-rundene v0.11.x, pluss en natt med feilretting som
fant ting ingen hadde merket. Kommer du fra v0.10.0 er alt under nytt for deg —
overskriftene fra betaene står lenger ned og gjelder fortsatt.

### Rettet: innstillinger som ikke ble tatt på alvor

Ni innstillinger ble vist og bekreftet i appen uten at motoren noen gang fikk
beskjed. De viktigste:

- **Automatisk sletting av gamle opptak virket ikke** — uansett hva du valgte,
  ble ingenting slettet automatisk. Nå følger motoren valget ditt. Sjekk
  gjerne verdien under **Innstillinger** før søndag, siden den nå betyr noe.
- **Bytte av oppdateringskanal ble ikke lagret.** Du kunne trykke «Ja, bruk
  beta» og forbli på stabil uten å få vite det. Nå lagres valget, og
  tekstlinjen under velgeren forteller hvilken kanal maskinen faktisk henter
  fra.
- Påminnelses-forsprang, inngangsvolum og «lær av rettelsene mine» nådde
  heller ikke fram. Alle gjør det nå, og en automatisk vakt hindrer at nye
  innstillinger kan havne i samme felle.

### Rettet: Integrasjoner-panelet sa «Lagret ✓» uten å lagre

Hele Integrasjoner-panelet kvitterte suksess mens ingenting ble tatt vare på.
Nå er elleve av funksjonene koblet til ordentlig lagring, og de som ennå ikke
finnes bak panelet sier det ærlig i stedet for å late som.

### Rettet: filnavn kunne havne i krasjrapporter

Feilmeldinger som nevnte filer med mellomrom i navnet («gudstjeneste 9. november.wav») kunne slippe deler av navnet gjennom vaskingen som anonym
diagnostikk går gjennom. Meldinger fødes nå rene ved kilden, og en automatisk
vakt passer på at nye feilmeldinger ikke kan gjøre samme feil.

### Raskere å jobbe med

En byggefeil gjorde at deler av appen ble bygget på nytt hver eneste gang,
uansett om noe var endret. Utviklingssyklusen er en femtedel raskere og
kvalitetskontrollen i skyen omtrent dobbelt så rask — noe som betyr at
rettelser når deg raskere.

---

## v0.11.1-beta.2 — appen begynner å lære av deg

> **Betaversjon.** Du får den fordi du står på beta-kanalen under
> **Innstillinger → System**. Bytt til «stable» der hvis du vil tilbake til
> vanlige utgivelser.

Denne versjonen handler om to ting: at appen kan bli bedre av å bli rettet på,
og at du kan se og styre nøyaktig hva den deler.

### Oppdateringer i to ringer, med nødbrems

Oppdateringer kommer nå fra Sunday Suites egen server i stedet for GitHub, og
det finnes to kanaler: «stable» og «beta». Du velger selv under
**Innstillinger → System**.

Det praktiske: en dårlig versjon kan stoppes for alle innen et minutt, i stedet
for å ligge ute til noen rekker å gjøre noe. Det som allerede er installert
berøres ikke — men ingen flere får den.

### Anonym diagnostikk, som du bestemmer over

Du blir spurt én gang om du vil dele anonym informasjon om hvordan programmet
oppfører seg. **Av som standard.** Svarer du nei, endrer ingenting seg.

Under **Innstillinger → System** kan du se den faktiske datapakken appen ville
sendt — ikke et eksempel, men de virkelige tallene — og be om at alt slettes.
Personvernerklæringen forklarer hva som sendes, hva som aldri sendes, og hvor
grensene faktisk går framfor hvor vi skulle ønske de gikk.

### Rettelsene dine blir husket

Når du flytter på appens gjetning om hvor prekenen begynner og slutter, lagres
det nå ved siden av opptaket. Åpner du filen igjen, står ditt valg — ikke
appens.

Ny visning i **Innstillinger → System** viser hva appen har lagt merke til
lokalt: hvor ofte den har bommet, og om forslaget systematisk kommer for tidlig
eller for sent. Ingenting derfra deles med noen med mindre du har slått på
diagnostikk.

Gjennomgangskøen fylles også automatisk etter en analyse, i stedet for å stå
tom.

### Rettet i denne betaen

Elleve feil funnet i en gjennomgang av forrige beta. De du ville merket:

- **Rettelsen din ble lagret og deretter ignorert.** Du korrigerte prekenvalget,
  alt så ut til å gå bra, og ved gjenåpning valgte editoren en annen blokk
  likevel.
- **«Oppdater automatisk» virket ikke.** Hverken ved oppstart eller når du slo
  den av — appen kontaktet serveren uansett. Nå gjør den ikke det.
- **Slettedialogen fortalte deg at sletting på serversiden ikke fantes.** Den
  fantes. Og en slettingsforespørsel gjort mens du var offline ble aldri
  utført.
- **Ett stille lydklipp kunne tømme hele gjennomgangskøen** — alle beslutninger
  om hva som var publisert eller forkastet, borte uten spor.
- **En beta-maskin kom aldri videre til en ferdig versjon.** Den ville stått
  fast og meldt «du er oppdatert» for alltid.

## v0.10.0 — når noe går galt, får du vite det

v0.9.0 ryddet i det du ser. Denne versjonen handler om det du _ikke_ ser: alle
stedene der appen visste at noe var galt, eller visste hvor lang tid noe kom til
å ta, og lot være å si det. Flere knapper som så ferdige ut hadde ingenting bak
seg — de har det nå.

### Appen sier fra — også når du ikke sitter foran maskinen

- **Feilet et opptak, får du beskjed.** Én varslingsvei er bygget for hele
  appen, og den brukes overalt: du får et varsel fra operativsystemet, en e-post
  hvis du har satt det opp, og et kall til webhooken din hvis du har en. Før
  kunne et opptak dø midt i gudstjenesten uten at noe som helst skjedde.
- **E-post virker.** E-postvarsling var bygget, men var aldri med i noen
  utgivelse — du kunne fylle ut alt og få ingenting. Nå er den med.
  SMTP-passordet lagres i nøkkelringen til maskinen (ikke i en fil), du kan
  velge hvilken avsenderadresse som skal stå på, og **Test e-post**-knappen
  sender en ekte melding.
- **Fem feil som pleide å skje i stillhet, snakker nå:** forhåndsopptaket som
  stopper, sky-opplastingen som feiler eller mister tilgangen, en gjenoppretting
  som ble hoppet over, lydenheten som forsvant før start, og lagringsplassen som
  tar slutt _mens_ det spilles inn.

### Innstillingene dine lagres på ordentlig

- **Kirkenavn, e-post- og webhook-innstillinger nådde aldri fram til motoren.**
  De lå bare i nettleserdelen av appen, mens den delen som faktisk sender
  varsler leste standardverdier. Alt du hadde fylt ut så riktig ut på skjermen
  og var borte for den som trengte det. Rettet — og med det også filnavnene som
  skulle inneholde menighetsnavnet.

### Du kan se hvor lenge det er igjen

- **Fremdrift med tid igjen** på det som tar tid: åpning av store filer,
  analyse, transkribering, eksport, lydforbedring, modellnedlasting og
  oppdatering. Anslaget er forsiktig og går aldri bakover; står det stille, sier
  det «beregner…» i stedet for å love noe.
- **Transkribering teller ekte.** Før hoppet den fra 0 % til ferdig. Nå følger
  den lyden gjennom opptaket.
- **Roligere strek.** Alle fremdriftsindikatorer tegnes mykt i stedet for å
  hoppe i trinn, og **Avbryt** svarer med én gang.

### Redigering er ryddet i tre faner

- **Lyd · Innhold · Klipp-verktøy.** Bølgeformen, tidslinjen og lagre-linjen
  står i ro; resten er delt i tre faner slik at editoren får plass på én skjerm
  uten å rulle. Forslag fra appen vises over fanene med en liten gullprikk på
  den fanen det gjelder, så du ikke går glipp av dem.
- **Tomme paneler roper ikke lenger** — de sier kort hva de er til for.

### Slettede opptak kan angres

- **Papirkurv.** Sletting spør ikke lenger — den bare gjør det, og gir deg en
  **Angre**-knapp i ni sekunder. Opptaket havner i en papirkurv sammen med alt
  som hører til (transkripsjon, kapitler, bilde, videofil), og ryddes først bort
  etter 30 dager. Ingenting forsvinner fra Historikk før du sier det.

### Direktesending og episodebilde

- **Direkte-siden viser ekte tall.** Bildefrekvens, bitrate og tilstand per
  destinasjon oppdateres én gang i sekundet mens du sender. Før var
  statuskortet tomt, «Live»-merket satt fast, og feilmeldinger kom som rå koder.
  Selve sendingen er fortsatt ikke testet på en ekte rigg, og siden sier det.
- **Episodebilde.** Du kan sette et standardbilde for alle opptak og et eget
  bilde per episode. De tre flatene som så ut som de gjorde dette, gjorde
  ingenting før nå.

### Lyd

- **Nivåmålerne viser kanalene som faktisk tas opp.** På et digitalbord kunne
  måleren på Hjem, Direkte og i oppsettet vise kanal 1–2 mens opptaket gikk på
  helt andre kanaler — du kunne godkjenne signalet på kanaler ingen tok opp.
- **Bare én ting eier mikrofonen om gangen.** Grensesnittet åpner ikke lenger
  lydenheter selv i det hele tatt; alle målere deler den samme målingen fra
  motoren.
- **Forhåndsopptak uten ffmpeg.** Bryteren for forhåndsopptak bruker nå den
  samme innebygde lydmotoren som opptaket, med én sammenhengende lydstrøm.
  Skjøten mellom det som ble bufret og det du starter er byte-nøyaktig — det
  hørbare hoppet er borte. Den gamle metoden ligger igjen som nødbryter.

### Motoren under

- **Nyere ffmpeg (8.1.2, fra 6.0).** Nedlastingen er låst til en bestemt
  versjon med sjekksum, og pakkes ut uten hjelpeprogrammer utenfra.
- **Vaktbikkja hører etter igjen.** Nyere ffmpeg endret én bokstav i sin egen
  fremdriftsrapport (`kB` → `KiB`). Appen leser den rapporten for å vite at
  opptaket lever — uten rettelsen ville den vært døv for at et opptak hadde
  stoppet, og oppstartslåsen ville hengt. Fanget og rettet før noen så det.

### Språk

Sju språk holdes i takt, tekst for tekst, gjennom hele runden.

## v0.9.0 — UX-gjennomgang

Denne versjonen retter seg mot den frivillige som skrur på opptaket søndag
morgen og ikke skal måtte lure på om det gikk bra. Ingenting av lydmotoren fra
v0.8.1 er rørt — det er grensesnittet, tilbakemeldingene og ærligheten i det du
ser som er bygget om.

### Du får vite hva som skjer

- **Glipp-varsel.** Hvis et planlagt opptak ikke ble til noe, sier appen det med
  én gang du åpner den — med hvilke opptak det gjaldt, og hvorfor det pleier å
  skje. Før måtte du oppdage det selv i Historikk.
- **Sjekk før start.** Et kort på Hjem forteller om noe står i veien for
  neste planlagte opptak (lydenhet borte, for lite lagringsplass, manglende
  tillatelse til mikrofon eller kamera) mens det ennå er tid til å ordne det.
- **Én sannhet om «neste opptak».** Fem steder i appen regnet ut hvert sitt svar
  på når neste opptak var, og de var ikke alltid enige. Nå er det ett svar.
- **«Fullfører opptak…».** Når du stopper, sier appen at den skriver ferdig fila
  i stedet for å se ut som om ingenting skjer.
- **Tap av data får sitt eget varsel** som blir stående til du har lest det, i
  stedet for å kaste deg til en annen side.
- **Menylinje-ikonet lever.** Ikonet viser om det spilles inn, menyen viser
  gjeldende status, og den følger språkvalget ditt.

### Færre steder å gå feil

- **Fem faner i Innstillinger i stedet for sju**: Lyd · Video · Opptak · Deling
  · System. «Publisering» og «Varsler» var to halvdeler av samme spørsmål — hvem
  som får opptaket etterpå — og er nå seksjoner under Deling.
- **Innstillinger lagres når du endrer dem**, med en «Lagret ✓»-kvittering. Den
  gamle «Lagre»-foten er borte — sammen med en feil der Lagre-knappen på
  Video-siden aldri kunne nås.
- **Ærlige flater.** Funksjoner uten noe bak seg i denne bygningen sier det rett
  ut («Kommer», «Ikke tilgjengelig», «Ikke konfigurert») og er slått av, i
  stedet for å ta imot klikk som ikke gjør noe.
- **Onboarding** har fått tilbake-knapp, og tidsplanen du setter opp der legges
  til i stedet for å overskrive det som allerede fantes.

### Redigering og historikk

- **Historikk** kan sorteres og filtreres, sletting spør først, og lyd- og
  videofil fra samme opptak paret aldri i Tauri-versjonen — det gjør de nå.
- **Preken-søket virker igjen**, sammen med gjennomgangskøen og eksport av
  transkripsjon (også som ren tekst).
- **Editoren** har fått en fastlåst lagre-linje som ikke forsvinner når du
  scroller, synlig resultat etter eksport, og hurtigtastene bak et «?».
- **Roligere bilde.** Zoom med hjulet og avspilling tegner én gang per bilde i
  stedet for å kjempe mot seg selv.

### Detaljene

- Alle systemdialoger («Er du sikker?») er erstattet med appens egne — de kan
  oversettes, de kan avbrytes med Escape, og de fryser ikke vinduet.
- Nivåmålerne oppfører seg likt på 30, 60 og 120 bilder i sekundet.
- Gullknappene har mørk tekst (var hvitt på gull — for lite kontrast),
  fokusringer er synlige, og sidebytte tilbakestiller rullingen.
- Automatisk stopp styres nå av motoren, ikke av grensesnittet.
- **Forhåndsopptak** («preroll») ligger bak en av-som-standard bryter merket
  eksperimentell. Ikke slå den på før du har testet den på riggen din.

### Språk

Sju språk holdes i takt. Et par tekster pekte fortsatt på faner som ikke finnes
lenger, og «Maks»-avlesningen under nivåmålerne var norsk uansett språk — begge
deler er rettet.
