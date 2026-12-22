using Avalonia;
using Avalonia.Controls;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;

namespace TentTimer.App.Views;

public partial class ScheduleEditor : UserControl
{
    readonly Dictionary<string, Border> modules = [];
    ModuleSlot[] order = [];
    bool original, showingAll;

    public ScheduleEditor()
    {
        InitializeComponent();
        // Do not let the picker silently revert incomplete typing to the old
        // valid date just before checking for unsaved changes or saving.
        DatePicker.DateValidationError += (_, _) =>
        {
            if (DataContext is MainViewModel { IsEditorOpen: true, IsEditorClosing: false, IsOnce: true } vm)
                vm.Date = null;
        };
        Fields.Viewport.Observe(EditorScroll, Fields, ShowAllFieldsButton);
        // Create the wrappers once before binding. Moving them keeps incomplete text, selection and focus.
        Fields.Children.Clear();
        Add("edit.action", ActionRow);
        Add("edit.name", ScheduleName);
        Add("edit.time", TimeRow);
        Add("edit.quick", QuickRow);
        Add("edit.when", PeriodRow);
        ApplyLayout(ThemeProfile.Default);
        ShowAllFieldsButton.Click += (_, _) =>
        {
            ShowFields(true);
            EditorScroll.ScrollToHome();
            EnabledSwitch.Focus();
        };

        void Add(string id, Control control)
        {
            var wrapper = new Border { Child = control };
            modules.Add(id, wrapper);
            Fields.Children.Add(wrapper);
        }
    }

    internal Control Field(string id) => modules[id];

    internal void ApplyLayout(ThemeProfile profile)
    {
        var slots = profile.Modules.Where(s => s.Page == LayoutPage.Editor).ToArray();
        if (!showingAll && order.SequenceEqual(slots)) return;
        order = slots;
        original = profile.IsOriginal(LayoutPage.Editor);
        for (var i = 0; i < order.Length; i++)
        {
            var current = Fields.Children.IndexOf(modules[order[i].Id]);
            if (current != i) Fields.Children.Move(current, i);
        }
        ShowFields(false);
    }

    void ShowFields(bool reveal)
    {
        showingAll = reveal;
        ShowAllFieldsButton.IsVisible = !reveal && order.Any(s => s.Hidden);
        Fields.Spacing = original ? 16 : 0;
        var free = CanvasLayout.IsFree(order, LayoutPage.Editor);
        foreach (var slot in order) modules[slot.Id].IsVisible = reveal || !slot.Hidden;
        // Give saved, visible frames priority over temporarily revealed fields. The original
        // slots remain unchanged even when a revealed frame needs to avoid an occupied space.
        var visible = free && reveal
            ? order.OrderBy(s => s.Hidden).Select(s => s with { Hidden = false }).ToArray()
            : order.Where(s => reveal || !s.Hidden).ToArray();
        for (var i = 0; i < visible.Length; i++)
        {
            var slot = visible[i];
            var wrapper = modules[slot.Id];
            var grouped = slot.Group is not null;
            var joinsPrevious = grouped && i > 0 && visible[i - 1].Group == slot.Group;
            var joinsNext = grouped && i + 1 < visible.Length && visible[i + 1].Group == slot.Group;
            var vertical = slot.Size switch { 1 => 2, 3 => 14, _ => 6 };
            wrapper.Classes.Set("fieldGroup", grouped || free);
            wrapper.Classes.Set("freeField", free);
            wrapper.Padding = original ? default : new Thickness(grouped || free ? 8 : 0, vertical);
            wrapper.Margin = original || free || i == 0 || joinsPrevious ? default : new Thickness(0, 4, 0, 0);
            wrapper.CornerRadius = grouped || free
                ? new CornerRadius(joinsPrevious ? 0 : 16, joinsPrevious ? 0 : 16, joinsNext ? 0 : 16, joinsNext ? 0 : 16)
                : default;
        }
        Fields.SetFrames(free ? visible : [], id => modules[id]);
    }

    public void BeginEditing()
    {
        if (showingAll) ShowFields(false);
        if (original || order.FirstOrDefault(s => !s.Hidden)?.Id == "edit.name")
        {
            ScheduleName.Focus();
            ScheduleName.SelectAll();
        }
        else if (ShowAllFieldsButton.IsVisible) ShowAllFieldsButton.Focus();
        else EnabledSwitch.Focus();
        EditorScroll.ScrollToHome();
    }
}
