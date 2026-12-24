using Avalonia.Controls;

namespace TentTimer.App.Views;

public partial class SchedulePage : UserControl
{
    public SchedulePage()
    {
        InitializeComponent();
        Design.ScheduleRowMotion.Attach(ScheduleList, RowFlight);
    }

    internal bool FlexibleClock { get; set; }

    internal static double ListLimit(int size) => size switch { 1 => 176, 3 => 460, _ => 300 };

    // Keep the same templates, container queries and commands in every placement.
    internal Control AsModule(string id, int size)
    {
        var page = (Grid)Content!;
        Control part = id switch
        {
            "clock" => ClockModule,
            "filter" => FilterModule,
            "clear" => ClearHistoryButton,
            "schedules" => ScheduleModule,
            _ => throw new ArgumentException(nameof(id))
        };
        ((Panel)part.Parent!).Children.Remove(part);
        page.Children.Clear();
        Grid.SetRow(part, 0);
        page.RowDefinitions = new RowDefinitions("*");
        part.IsVisible = true;
        part.Margin = default;
        page.Children.Add(part);
        switch (id)
        {
            case "clock":
                Classes.Set("dense", size == 1);
                if (size != 1)
                    SizeChanged += (_, e) =>
                    {
                        var normalHeight = e.NewSize.Width <= 570 ? 130 : 162;
                        Classes.Set("dense", FlexibleClock && e.NewSize.Height < normalHeight - 1);
                    };
                break;
            case "filter":
                FilterModule.Children.Remove(ClearHistoryArea);
                HistoryLabel.Bind(IsVisibleProperty, new Avalonia.Data.Binding(nameof(ViewModels.IScheduleView.IsPastPage)));
                break;
            case "clear":
                ClearLabel.Classes.Remove("toolsLabel");
                ClearHistoryButton.Classes.Remove("plain");
                ClearHistoryButton.Classes.Add("danger");
                break;
            case "schedules":
                ScheduleModule.Children.Remove(EmptyQuickActions);
                ((Panel)EmptySchedules.Parent!).Children.Remove(EmptySchedules);
                EmptyArea.Children.Clear();
                EmptyArea.Children.Add(EmptySchedules);
                MinHeight = size switch { 1 => 88, 3 => 170, _ => 116 };
                MaxHeight = ListLimit(size);
                break;
        }
        return this;
    }
}
