<script lang="ts">
	import { fade, fly } from 'svelte/transition';

	let {
		isOpen = false,
		initialPath = '',
		recentProjects = [],
		title = 'Select Workspace Folder',
		onSelect = () => {},
		onClose = () => {}
	}: {
		isOpen?: boolean;
		initialPath?: string;
		recentProjects?: string[];
		title?: string;
		onSelect?: (selectedPath: string) => void;
		onClose?: () => void;
	} = $props();

	type DirEntry = {
		name: string;
		isGit: boolean;
	};

	let currentPath = $state('');
	let inputPath = $state('');
	let parentPath = $state<string | null>(null);
	let dirDetails = $state<DirEntry[]>([]);
	let drives = $state<string[]>([]);
	let isCurrentGit = $state(false);
	let isLoading = $state(false);
	let filterQuery = $state('');
	let errorMessage = $state('');
	let isTryingNative = $state(false);

	const loadPath = async (target: string = '') => {
		isLoading = true;
		errorMessage = '';
		filterQuery = '';
		try {
			const query = target ? `?path=${encodeURIComponent(target)}` : '';
			const res = await fetch(`/api/git/picker${query}`);
			const data = await res.json();
			if (data.success) {
				currentPath = data.currentPath;
				inputPath = data.currentPath;
				parentPath = data.parentPath;
				dirDetails = data.dirDetails || (data.directories || []).map((d: string) => ({ name: d, isGit: false }));
				drives = data.drives || [];
				isCurrentGit = Boolean(data.isGit);
			} else {
				errorMessage = data.error || 'Failed to open directory';
			}
		} catch (e) {
			errorMessage = (e as Error).message || 'Network error while loading directory';
		} finally {
			isLoading = false;
		}
	};

	$effect(() => {
		if (isOpen) {
			loadPath(initialPath || currentPath);
		}
	});

	const handleKeydown = (e: KeyboardEvent) => {
		if (!isOpen) return;
		if (e.key === 'Escape') {
			onClose();
		}
	};

	const filteredDirs = $derived(
		filterQuery.trim()
			? dirDetails.filter((d) => d.name.toLowerCase().includes(filterQuery.toLowerCase()))
			: dirDetails
	);

	// Breadcrumb segments from currentPath
	const breadcrumbs = $derived.by(() => {
		if (!currentPath) return [];
		const sep = currentPath.includes('/') ? '/' : '\\';
		const parts = currentPath.split(/[/\\]/).filter(Boolean);
		const crumbs: { label: string; path: string }[] = [];

		let accumulated = '';
		parts.forEach((part, index) => {
			if (index === 0 && currentPath.match(/^[a-zA-Z]:/)) {
				// Windows drive like "D:"
				accumulated = part + sep;
				crumbs.push({ label: accumulated, path: accumulated });
			} else {
				accumulated = accumulated
					? accumulated.endsWith(sep)
						? accumulated + part
						: accumulated + sep + part
					: part;
				crumbs.push({ label: part, path: accumulated });
			}
		});
		return crumbs;
	});

	const handleInputSubmit = (e: SubmitEvent | MouseEvent) => {
		e.preventDefault();
		if (inputPath.trim()) {
			loadPath(inputPath.trim());
		}
	};

	const selectFolder = (folderName: string) => {
		const sep = currentPath.includes('/') ? '/' : '\\';
		const nextPath = currentPath.endsWith(sep)
			? currentPath + folderName
			: currentPath + sep + folderName;
		loadPath(nextPath);
	};

	const confirmCurrent = () => {
		if (currentPath) {
			onSelect(currentPath);
		}
	};

	const tryNativePicker = async () => {
		if (isTryingNative) return;
		isTryingNative = true;
		try {
			const query = currentPath ? `?initialPath=${encodeURIComponent(currentPath)}` : '';
			const res = await fetch(`/api/git/picker/native${query}`);
			const data = await res.json();
			if (data.success && data.path) {
				onSelect(data.path);
			} else if (data.error && !data.cancelled) {
				errorMessage = data.error;
			}
		} catch {
			errorMessage = 'Native picker failed to open';
		} finally {
			isTryingNative = false;
		}
	};
</script>

<svelte:window onkeydown={handleKeydown} />

{#if isOpen}
	<div
		class="fixed inset-0 z-200 flex items-center justify-center p-3 sm:p-6"
		in:fade={{ duration: 120 }}
	>
		<!-- Backdrop -->
		<!-- svelte-ignore a11y_click_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div
			class="absolute inset-0 bg-black/60 backdrop-blur-sm transition-opacity"
			onclick={onClose}
		></div>

		<!-- Dialog Modal Container -->
		<div
			class="relative flex h-full max-h-[85vh] w-full max-w-4xl flex-col overflow-hidden rounded-2xl border border-base-content/15 bg-base-100 shadow-2xl"
			in:fly={{ y: 20, duration: 200 }}
		>
			<!-- ── Header ── -->
			<div
				class="flex items-center justify-between border-b border-base-content/10 bg-base-200/50 px-5 py-3.5"
			>
				<div class="flex items-center gap-2.5">
					<div
						class="flex h-8 w-8 items-center justify-center rounded-xl bg-primary/10 text-primary shadow-inner"
					>
						<svg
							xmlns="http://www.w3.org/2000/svg"
							width="16"
							height="16"
							viewBox="0 0 24 24"
							fill="none"
							stroke="currentColor"
							stroke-width="2.5"
							stroke-linecap="round"
							stroke-linejoin="round"
						>
							<path
								d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"
							></path>
						</svg>
					</div>
					<div>
						<h3 class="text-xs font-black tracking-widest uppercase text-base-content">
							{title}
						</h3>
						<p class="text-[10px] font-medium opacity-50">
							Explore directories or paste path directly
						</p>
					</div>
				</div>

				<div class="flex items-center gap-2">
					{#if isCurrentGit}
						<span
							class="badge badge-success badge-sm gap-1 rounded-md font-mono text-[9px] font-bold uppercase tracking-wider"
						>
							<svg
								xmlns="http://www.w3.org/2000/svg"
								width="10"
								height="10"
								viewBox="0 0 24 24"
								fill="none"
								stroke="currentColor"
								stroke-width="3"
							>
								<polyline points="20 6 9 17 4 12"></polyline>
							</svg>
							Git Repo
						</span>
					{/if}

					<button
						class="btn btn-circle btn-ghost btn-xs text-base-content/60 hover:bg-base-content/10 hover:text-base-content"
						onclick={onClose}
						aria-label="Close"
					>
						<svg
							xmlns="http://www.w3.org/2000/svg"
							width="14"
							height="14"
							viewBox="0 0 24 24"
							fill="none"
							stroke="currentColor"
							stroke-width="2.5"
							stroke-linecap="round"
							stroke-linejoin="round"
						>
							<line x1="18" y1="6" x2="6" y2="18"></line>
							<line x1="6" y1="6" x2="18" y2="18"></line>
						</svg>
					</button>
				</div>
			</div>

			<!-- ── Address / Input Bar ── -->
			<div class="border-b border-base-content/10 bg-base-200/30 p-3.5">
				<form onsubmit={handleInputSubmit} class="flex items-center gap-2">
					<button
						type="button"
						class="btn btn-sm btn-ghost border border-base-content/10 font-bold"
						disabled={!parentPath || isLoading}
						onclick={() => parentPath && loadPath(parentPath)}
						title="Go Up (Parent Directory)"
					>
						<svg
							xmlns="http://www.w3.org/2000/svg"
							width="14"
							height="14"
							viewBox="0 0 24 24"
							fill="none"
							stroke="currentColor"
							stroke-width="2.5"
							stroke-linecap="round"
							stroke-linejoin="round"
						>
							<line x1="12" y1="19" x2="12" y2="5"></line>
							<polyline points="5 12 12 5 19 12"></polyline>
						</svg>
						<span class="hidden sm:inline text-[10px]">Up</span>
					</button>

					<div class="relative flex-1">
						<input
							type="text"
							bind:value={inputPath}
							placeholder="Paste or type full path (e.g. D:\MyProjects\app)..."
							class="input input-sm w-full rounded-xl border border-base-content/15 bg-base-100 font-mono text-xs focus:border-primary focus:outline-none"
						/>
					</div>

					<button
						type="submit"
						class="btn btn-sm btn-neutral px-4 font-bold text-[10px] uppercase tracking-wider"
						disabled={isLoading}
					>
						Go
					</button>

					<button
						type="button"
						class="btn btn-sm btn-ghost border border-base-content/10 text-[10px] font-bold"
						onclick={() => loadPath(currentPath)}
						title="Refresh"
					>
						<svg
							xmlns="http://www.w3.org/2000/svg"
							width="13"
							height="13"
							viewBox="0 0 24 24"
							fill="none"
							stroke="currentColor"
							stroke-width="2.5"
							stroke-linecap="round"
							stroke-linejoin="round"
							class={isLoading ? 'animate-spin' : ''}
						>
							<path d="M21.5 2v6h-6M21.34 15.57a10 10 0 1 1-.57-8.38l5.67-5.67"></path>
						</svg>
					</button>
				</form>

				<!-- ── Drives & Breadcrumbs ── -->
				<div class="mt-2.5 flex flex-wrap items-center gap-1.5 overflow-x-auto text-[10px]">
					{#if drives.length > 0}
						<span class="font-bold tracking-wider uppercase opacity-40">DRIVES:</span>
						{#each drives as drive (drive)}
							<button
								type="button"
								class="btn btn-xs rounded-lg font-mono font-bold {currentPath.toLowerCase().startsWith(drive.toLowerCase()) ? 'btn-primary' : 'btn-ghost border border-base-content/10'}"
								onclick={() => loadPath(drive)}
							>
								{drive}
							</button>
						{/each}
						<span class="opacity-20">|</span>
					{/if}

					<!-- Breadcrumbs Navigation -->
					<div class="flex flex-wrap items-center gap-1">
						{#each breadcrumbs as crumb, i (crumb.path)}
							{#if i > 0}
								<span class="font-bold opacity-30">/</span>
							{/if}
							<button
								type="button"
								class="rounded-md px-1.5 py-0.5 font-mono text-[10px] font-bold transition-colors hover:bg-primary/20 hover:text-primary {i === breadcrumbs.length - 1 ? 'bg-base-content/10 text-primary' : 'opacity-70'}"
								onclick={() => loadPath(crumb.path)}
							>
								{crumb.label}
							</button>
						{/each}
					</div>
				</div>
			</div>

			<!-- ── Main Explorer Body ── -->
			<div class="flex flex-1 overflow-hidden">
				<!-- Left Sidebar: Recent / Quick Jump -->
				<div
					class="hidden w-52 flex-col border-r border-base-content/10 bg-base-200/20 p-3 sm:flex"
				>
					<span class="mb-2 text-[9px] font-black tracking-widest uppercase opacity-45">
						RECENT WORKSPACES
					</span>
					<div class="custom-scrollbar flex flex-1 flex-col gap-1 overflow-y-auto">
						{#if recentProjects && recentProjects.length > 0}
							{#each recentProjects as project (project)}
								{@const name = project.split(/[/\\]/).filter(Boolean).pop() || project}
								<button
									type="button"
									class="flex flex-col items-start rounded-xl p-2 text-left transition-all hover:bg-primary/10 hover:text-primary {currentPath.toLowerCase() === project.toLowerCase() ? 'bg-primary/15 border border-primary/30' : ''}"
									onclick={() => loadPath(project)}
									title={project}
								>
									<span class="w-full truncate text-[11px] font-bold">{name}</span>
									<span class="w-full truncate font-mono text-[9px] opacity-40">{project}</span>
								</button>
							{/each}
						{:else}
							<div class="py-4 text-center text-[10px] italic opacity-40">
								No recent workspaces
							</div>
						{/if}
					</div>
				</div>

				<!-- Right: Directory Content -->
				<div class="flex flex-1 flex-col overflow-hidden bg-base-100">
					<!-- Filter Search Bar -->
					<div
						class="flex items-center justify-between border-b border-base-content/10 px-4 py-2 text-xs"
					>
						<div class="flex items-center gap-2">
							<svg
								xmlns="http://www.w3.org/2000/svg"
								width="12"
								height="12"
								viewBox="0 0 24 24"
								fill="none"
								stroke="currentColor"
								stroke-width="2.5"
								class="opacity-40"
							>
								<circle cx="11" cy="11" r="8"></circle>
								<line x1="21" y1="21" x2="16.65" y2="16.65"></line>
							</svg>
							<input
								type="text"
								bind:value={filterQuery}
								placeholder="Filter folders in this directory..."
								class="w-48 sm:w-64 bg-transparent text-[11px] font-medium outline-none placeholder:opacity-40"
							/>
						</div>
						<span class="font-mono text-[10px] opacity-45">
							{filteredDirs.length} folder{filteredDirs.length !== 1 ? 's' : ''}
						</span>
					</div>

					<!-- Error alert if any -->
					{#if errorMessage}
						<div
							class="m-3 flex items-center justify-between rounded-xl border border-error/20 bg-error/10 px-3 py-2 text-xs text-error"
						>
							<span>{errorMessage}</span>
							<button
								type="button"
								class="btn btn-ghost btn-xs text-error"
								onclick={() => (errorMessage = '')}>Dismiss</button
							>
						</div>
					{/if}

					<!-- Folder Grid / List -->
					<div class="custom-scrollbar flex-1 overflow-y-auto p-4">
						{#if isLoading}
							<div class="flex h-48 flex-col items-center justify-center gap-2 opacity-50">
								<span class="loading loading-md loading-spinner text-primary"></span>
								<span class="text-xs font-semibold">Loading directory...</span>
							</div>
						{:else if filteredDirs.length === 0}
							<div class="flex h-48 flex-col items-center justify-center gap-2 opacity-30">
								<svg
									xmlns="http://www.w3.org/2000/svg"
									width="32"
									height="32"
									viewBox="0 0 24 24"
									fill="none"
									stroke="currentColor"
									stroke-width="1.5"
								>
									<path
										d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"
									></path>
								</svg>
								<span class="text-xs italic">
									{filterQuery ? 'No folders match the filter' : 'No subdirectories found'}
								</span>
							</div>
						{:else}
							<div class="grid grid-cols-1 gap-2 sm:grid-cols-2 md:grid-cols-3">
								{#each filteredDirs as dir (dir.name)}
									<button
										type="button"
										class="group flex items-center justify-between gap-2 rounded-xl border border-base-content/8 bg-base-200/40 p-2.5 text-left transition-all hover:border-primary/40 hover:bg-primary/10 hover:shadow-sm"
										onclick={() => selectFolder(dir.name)}
										title={`Open ${dir.name}`}
									>
										<div class="flex min-w-0 items-center gap-2.5">
											<div
												class="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-base-100 text-warning transition-colors group-hover:bg-primary/20 group-hover:text-primary"
											>
												<svg
													xmlns="http://www.w3.org/2000/svg"
													width="14"
													height="14"
													viewBox="0 0 24 24"
													fill="currentColor"
												>
													<path
														d="M20 5h-9.586L8.707 3.293A.997.997 0 0 0 8 3H4c-1.103 0-2 .897-2 2v14c0 1.103.897 2 2 2h16c1.103 0 2-.897 2-2V7c0-1.103-.897-2-2-2z"
													></path>
												</svg>
											</div>
											<span
												class="truncate text-xs font-bold text-base-content group-hover:text-primary"
											>
												{dir.name}
											</span>
										</div>

										{#if dir.isGit}
											<span
												class="badge badge-primary badge-xs rounded font-mono text-[8px] font-black uppercase opacity-70 group-hover:opacity-100"
												title="Git repository detected"
											>
												git
											</span>
										{/if}
									</button>
								{/each}
							</div>
						{/if}
					</div>
				</div>
			</div>

			<!-- ── Footer Actions ── -->
			<div
				class="flex flex-wrap items-center justify-between gap-3 border-t border-base-content/10 bg-base-200/50 px-5 py-3.5"
			>
				<div class="flex min-w-0 flex-1 items-center gap-2">
					<span class="text-[10px] font-black tracking-widest uppercase opacity-45">TARGET:</span>
					<span
						class="truncate font-mono text-xs font-bold text-primary"
						title={currentPath}
					>
						{currentPath || 'None'}
					</span>
				</div>

				<div class="flex items-center gap-2">
					<button
						type="button"
						class="btn btn-sm btn-ghost text-[10px] font-bold opacity-60 hover:opacity-100"
						onclick={tryNativePicker}
						disabled={isTryingNative}
						title="Open native Windows Explorer dialog (alternative)"
					>
						{#if isTryingNative}
							<span class="loading loading-spinner loading-xs"></span>
						{:else}
							<svg
								xmlns="http://www.w3.org/2000/svg"
								width="12"
								height="12"
								viewBox="0 0 24 24"
								fill="none"
								stroke="currentColor"
								stroke-width="2"
							>
								<rect x="3" y="3" width="18" height="18" rx="2" ry="2"></rect>
								<line x1="9" y1="3" x2="9" y2="21"></line>
							</svg>
						{/if}
						<span>Windows Dialog</span>
					</button>

					<button
						type="button"
						class="btn btn-sm rounded-xl px-5 font-bold uppercase btn-ghost"
						onclick={onClose}
					>
						Cancel
					</button>

					<button
						type="button"
						class="btn btn-sm rounded-xl px-6 font-black uppercase shadow-md btn-primary"
						disabled={!currentPath || isLoading}
						onclick={confirmCurrent}
					>
						<svg
							xmlns="http://www.w3.org/2000/svg"
							width="13"
							height="13"
							viewBox="0 0 24 24"
							fill="none"
							stroke="currentColor"
							stroke-width="3"
						>
							<polyline points="20 6 9 17 4 12"></polyline>
						</svg>
						Select This Folder
					</button>
				</div>
			</div>
		</div>
	</div>
{/if}
