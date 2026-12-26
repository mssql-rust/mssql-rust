<script>
	import ArticleLayout from '#lib/lily/components/ArticleLayout.svelte';
	import Hero from '#lib/lily/components/Hero.svelte';
	import ButtonGroup from '#lib/lily/components/ButtonGroup.svelte';
	import ActionLink from '#lib/lily/components/ActionLink.svelte';
	import Card from '#lib/lily/components/Card.svelte';
	import FeatureCard from '#lib/lily/components/FeatureCard.svelte';
	import Badge from '#lib/lily/components/Badge.svelte';
	import InformationCallout from '#lib/lily/components/InformationCallout.svelte';
	import ClipboardCopyButton from '#lib/lily/components/ClipboardCopyButton.svelte';
	import {
		CRATES_IO,
		DOCS_RS,
		REPOSITORY,
		SITE_NAME,
		SITE_URL,
		TIBERIUS
	} from '#lib/site.js';

	let { data } = $props();

	const installCommand = 'cargo add mssql';
	let copied = $state(false);

	const features = [
		{
			heading: 'Three TLS backends',
			description:
				'rustls (with aws-lc-rs, or provider-neutral via rustls-no-provider), native-tls, or vendored OpenSSL — pick the one that fits your platform and deployment, including TDS 8.0 "Strict" encryption.'
		},
		{
			heading: 'Flexible authentication',
			description:
				'SQL Server logins, Windows/NTLM (including a pure-Rust backend for Unix), Kerberos/GSSAPI, and Azure AD tokens.'
		},
		{
			heading: 'Runtime-independent',
			description:
				'Built on futures-rs traits, not a specific executor — works with Tokio or smol.'
		},
		{
			heading: 'Bulk insert, done well',
			description:
				'SqlBulkCopyOptions, column selection, ORDER hints, and CA-certificate bundles for locked-down environments.'
		},
		{
			heading: 'Stored procedures with OUTPUT parameters',
			description:
				'call_procedure calls a procedure by name, binds OUTPUT parameters with ProcParam, and reads back OUTPUT values and the RETURN status through into_output_params.'
		},
		{
			heading: 'JSON-ready results',
			description:
				'Row, Column, ColumnData, TokenRow, Numeric, and the time/xml types derive Serialize/Deserialize behind an opt-in serde feature, so query results round-trip through serde_json.'
		},
		{
			heading: 'A clear MSRV policy',
			description:
				'Minimum supported Rust version tracks current stable minus two minor releases, enforced in CI.'
		},
		{
			heading: 'Security-focused maintenance',
			description:
				'Regular dependency upgrades, cargo-deny and cargo-audit review, continuous token-decoder fuzzing, and 99%+ production test coverage verified live against SQL Server 2022 and 2025.'
		}
	];

	const siteDescription =
		'mssql is a native, async Rust client for Microsoft SQL Server (TDS), forked from Tiberius to prioritize ongoing maintenance and security updates.';

	const schemaOrg = {
		'@context': 'https://schema.org',
		'@graph': [
			{
				'@type': 'WebSite',
				'@id': `${SITE_URL}/#website`,
				url: `${SITE_URL}/`,
				name: SITE_NAME,
				description: siteDescription
			},
			{
				'@type': 'SoftwareSourceCode',
				'@id': `${SITE_URL}/#software`,
				name: SITE_NAME,
				description: siteDescription,
				url: `${SITE_URL}/`,
				codeRepository: REPOSITORY,
				programmingLanguage: 'Rust',
				runtimePlatform: ['Tokio', 'smol'],
				license: [
					'https://spdx.org/licenses/MIT.html',
					'https://spdx.org/licenses/Apache-2.0.html',
					'https://spdx.org/licenses/CECILL-B.html'
				],
				isBasedOn: TIBERIUS,
				sameAs: [CRATES_IO, DOCS_RS, REPOSITORY, 'https://gitlab.com/mssql-rust/mssql-rust']
			},
			{
				'@type': 'FAQPage',
				'@id': `${SITE_URL}/#faq`,
				mainEntity: [
					{
						'@type': 'Question',
						name: 'What is mssql and how does it relate to Tiberius?',
						acceptedAnswer: {
							'@type': 'Answer',
							text: 'mssql is a native, asynchronous Rust Tabular Data Stream (TDS) client for Microsoft SQL Server. It is a community fork of Tiberius (forked at v0.12.3) that preserves the full commit history and focuses on ongoing maintenance, security updates, and current SQL Server and TDS protocol support via small, focused changes.'
						}
					},
					{
						'@type': 'Question',
						name: 'Which SQL Server and Azure SQL versions are supported?',
						acceptedAnswer: {
							'@type': 'Answer',
							text: 'SQL Server 2017, 2019, 2022, and 2025 (plus Azure SQL Edge) are tested in CI over TLS. SQL Server 2022+ and Azure SQL Database / Managed Instance support TDS 8.0 Strict encryption, and SQL Server 2025 adds support for the json and vector types. SQL Server 2005 through 2016 should work (disable the tds73 feature for SQL Server 2005).'
						}
					},
					{
						'@type': 'Question',
						name: 'Which async runtimes and TLS backends does mssql support?',
						acceptedAnswer: {
							'@type': 'Answer',
							text: 'mssql is runtime-independent over futures-rs traits and works with Tokio (via tokio_util::compat) or smol. It supports three TLS backends: native-tls (default), rustls (with aws-lc-rs preferring the X25519MLKEM768 hybrid group on TLS 1.3 Strict connections, or provider-neutral via rustls-no-provider), and vendored-openssl.'
						}
					},
					{
						'@type': 'Question',
						name: "What is mssql's Minimum Supported Rust Version (MSRV) policy?",
						acceptedAnswer: {
							'@type': 'Answer',
							text: 'mssql tracks the current stable Rust release minus two minor versions (N-2), declared in Cargo.toml under rust-version and verified by a dedicated CI job.'
						}
					},
					{
						'@type': 'Question',
						name: 'Under what licenses is mssql distributed?',
						acceptedAnswer: {
							'@type': 'Answer',
							text: 'mssql is distributed under MIT OR Apache-2.0 OR CECILL-B, preserving the upstream MIT and Apache-2.0 license options from Tiberius and adding CeCILL-B as a third option.'
						}
					}
				]
			}
		]
	};

	const schemaOrgJson = JSON.stringify(schemaOrg).replace(/</g, '\\u003c');
</script>

<svelte:head>
	<title>{data.title}</title>
	<meta
		name="description"
		content={siteDescription}
	/>
	<link rel="canonical" href={`${SITE_URL}/`} />
	<meta property="og:title" content={data.title} />
	<meta
		property="og:description"
		content="A native, async Rust client for Microsoft SQL Server (TDS), forked from Tiberius to prioritize ongoing maintenance and security updates."
	/>
	<meta property="og:type" content="website" />
	<meta property="og:url" content={`${SITE_URL}/`} />
	{@html `<script type="application/ld+json">${schemaOrgJson}</` + 'script>'}
</svelte:head>

<Hero label="Introduction">
	<h1 class="hero-headline">{SITE_NAME}</h1>
	<p class="hero-tagline">
		A native, asynchronous Rust client for Microsoft SQL Server, speaking the TDS protocol
		directly — no ODBC or C driver layer.
	</p>
	<ButtonGroup label="Primary actions" class="hero-actions">
		<ActionLink class="button" href={DOCS_RS}>Read the docs</ActionLink>
		<ActionLink class="button button-secondary" href={REPOSITORY}>View on GitHub</ActionLink>
	</ButtonGroup>
</Hero>

<InformationCallout label="Note" class="fork-callout">
	<p>
		<strong>{SITE_NAME}</strong> is a friendly fork of
		<a href={TIBERIUS}>Tiberius</a>, the TDS client originally created by Prisma and its
		contributors. Many thanks to the Tiberius team and community for the work this fork builds
		on — full commit history, same MIT/Apache-2.0 licenses (plus CeCILL-B), same goals. This fork exists to
		prioritize ongoing maintenance and security updates: current SQL Server and TDS protocol
		versions, small focused changes over large rewrites.
	</p>
</InformationCallout>

<ArticleLayout label="Getting started" class="install-section">
	<h2>Install</h2>
	<div class="install-row">
		<pre class="code-block install-command"><code class="code">{installCommand}</code></pre>
		<ClipboardCopyButton
			class="button"
			text={installCommand}
			label="Copy install command"
			onsuccess={() => (copied = true)}
		>
			{copied ? 'Copied' : 'Copy'}
		</ClipboardCopyButton>
	</div>
	<p>
		Or add it to <code class="code">Cargo.toml</code> directly, then see the
		<a href={DOCS_RS}>API documentation</a> for connecting, querying, and bulk-inserting rows.
	</p>
</ArticleLayout>

<section class="feature-section" aria-labelledby="features-heading">
	<h2 id="features-heading">Why mssql</h2>
	<div class="feature-grid">
		{#each features as feature (feature.heading)}
			<FeatureCard heading={feature.heading} description={feature.description} />
		{/each}
	</div>
</section>

<ArticleLayout label="Supported SQL Server versions" class="versions-section">
	<h2>Supported SQL Server versions</h2>
	<p>
		Tested against these versions in CI on crate pull requests and pushes to
		<code class="code">main</code>, over a real TLS connection:
	</p>
	<div class="version-badges">
		<Badge type="success">2025</Badge>
		<Badge type="success">2022</Badge>
		<Badge type="success">2019</Badge>
		<Badge type="success">2017</Badge>
		<Badge>2016 and earlier — should work</Badge>
	</div>
</ArticleLayout>

<Card heading="Read the source" href={REPOSITORY} class="source-card">
	<p>
		The crate's full history — including every commit from Tiberius before the fork — lives at
		<a href={REPOSITORY}>{REPOSITORY.replace('https://', '')}</a>, mirrored on GitLab and
		Codeberg. Published to <a href={CRATES_IO}>crates.io</a> as <code class="code">mssql</code>.
	</p>
</Card>
